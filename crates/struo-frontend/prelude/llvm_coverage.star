def _llvm_coverage_adapter():
    return _native_coverage_process_support() + '''def llvm_functions(native, executed_only):
    # Each function starts where its first region does, in that region's
    # file; names stay mangled for the merge to demangle and fold. A test
    # reports only the functions it ran, and discovery reports them all.
    functions = {}
    for data in native.get('data', []):
        for function in data.get('functions', []):
            regions = function.get('regions') or []
            if not regions or (executed_only and function.get('count') == 0):
                continue
            first = regions[0]
            if type(function.get('count')) is not int or function['count'] < 0 or first[0] < 1:
                raise ValueError('invalid function counter')
            path = pathlib.Path(function['filenames'][first[5]]).resolve()
            functions.setdefault(path, []).append({'name': function['name'], 'line_number': first[0], 'execution_count': function['count'] if executed_only else 0})
    return functions


def llvm_function_universe(options, profiles, path):
    # Every function of the measured sources, from the discovery run's
    # profile, so the merge also reports the functions no test ran.
    universe = {}
    try:
        if not profiles:
            raise ValueError('missing discovery coverage profile')
        output = pathlib.Path(path).resolve()
        profile = str(output.parent / 'discovery.profdata')
        subprocess.run([options['profdata'], 'merge', '-sparse', *profiles, '-o', profile], check=True)
        exported = output.parent / 'discovery-coverage.json'
        with exported.open('wb') as stream:
            subprocess.run([options['cov'], 'export', options['binary'], '-instr-profile=' + profile], check=True, stdout=stream)
        if exported.stat().st_size > 16 * 1024 * 1024:
            raise ValueError('coverage export exceeds observation limit')
        functions = llvm_functions(json.loads(exported.read_text()), executed_only=False)
        root = pathlib.Path.cwd().resolve()
        for source in options['sources']:
            absolute = pathlib.Path(source).resolve()
            universe[absolute.relative_to(root).as_posix()] = functions.get(absolute, [])
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        print('incomplete LLVM function list: ' + str(error))
        universe = {}
    pathlib.Path(path).write_text(json.dumps(universe))

def llvm_lines(native_file):
    # Each line's highest count among the segments covering it.
    lines = {}
    segments = native_file['segments']
    for index, segment in enumerate(segments):
        line, column, count, has_count, entry = segment[:5]
        gap = len(segment) > 5 and segment[5]
        if not has_count or gap:
            continue
        if type(count) is not int or count < 0 or line < 1:
            raise ValueError('invalid coverage counter')
        end = segments[index + 1] if index + 1 < len(segments) else segment
        last = end[0] - (1 if end[1] == 1 and end[0] > line else 0)
        if last - line > 100000:
            raise ValueError('invalid coverage range')
        for number in range(line, last + 1):
            lines[number] = max(lines.get(number, 0), count)
    return lines

def llvm_observation(options, report, directory, process_complete=None):
    files = []
    complete = report.get('status') == 'passed' and len(report.get('cases', [])) == 1
    try:
        complete = complete and (single_native_process(directory) if process_complete is None else process_complete)
        profiles = sorted(glob.glob(directory + '/*.profraw'))
        if len(profiles) != 1:
            raise ValueError('missing or subprocess coverage profiles')
        profile = directory + '/merged.profdata'
        subprocess.run([options['profdata'], 'merge', '-sparse', *profiles, '-o', profile], check=True)
        exported = pathlib.Path(directory, 'coverage.json')
        with exported.open('wb') as stream:
            subprocess.run([options['cov'], 'export', options['binary'], '-instr-profile=' + profile], check=True, stdout=stream)
        if exported.stat().st_size > 16 * 1024 * 1024:
            raise ValueError('coverage export exceeds observation limit')
        native = json.loads(exported.read_text())
        root = pathlib.Path.cwd().resolve()
        indexed = {}
        for data in native.get('data', []):
            for file in data.get('files', []):
                path = pathlib.Path(file['filename']).resolve()
                if path in indexed:
                    raise ValueError('duplicate coverage file')
                indexed[path] = file
        functions = llvm_functions(native, executed_only=True) if options.get('functions') else {}
        for source in options['sources']:
            absolute = pathlib.Path(source).resolve()
            lines = llvm_lines(indexed[absolute])
            if not lines:
                raise ValueError('empty instrumented source')
            numbers = sorted(lines)
            files.append({'path': absolute.relative_to(root).as_posix(), 'line_numbers': numbers, 'execution_counts': [lines[line] for line in numbers], **({'functions': functions.get(absolute, [])} if options.get('functions') else {})})
        # The test files the test ran, outside the measured sources: its
        # evidence names them, so a changed one selects only the tests that
        # ran it. Coverage figures leave test code out, so each carries only
        # the lines it hit and how many it has.
        for source in options.get('test_sources', []):
            absolute = pathlib.Path(source).resolve()
            lines = llvm_lines(indexed[absolute]) if absolute in indexed else {}
            hits = sorted(line for line, count in lines.items() if count > 0)
            if hits:
                files.append({'path': absolute.relative_to(root).as_posix(), 'is_test': True, 'executable_lines': len(lines), 'line_numbers': hits, 'execution_counts': [lines[line] for line in hits]})
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        print('incomplete LLVM coverage: ' + str(error))
        complete = False
    report['coverage'] = {'tool': 'llvm', 'tool_version': options['version'], 'platform': platform.system().lower() + '/' + platform.machine(), 'partial': not complete, 'files': files}
    return report
'''
