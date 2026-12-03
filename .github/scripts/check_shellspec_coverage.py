import argparse
from pathlib import Path
import sys
import xml.etree.ElementTree as ET


def read_cases(path):
    root = ET.parse(path).getroot()
    for suite in root.iter():
        if suite.tag in ["testsuite", "testsuites"] and any(
            int(suite.get(attribute, "0")) != 0 for attribute in ["errors", "failures"]
        ):
            raise ValueError(f"Report declares failures or errors in {path}")
    cases = root.findall(".//testcase")
    if not cases:
        raise ValueError(f"No examples reported in {path}")
    result = {}
    for case in cases:
        key = (case.get("classname"), case.get("name"))
        if not all(key):
            raise ValueError(f"Missing example identity in {path}: {key}")
        result.setdefault(key, []).append(case)
    return result


def check_reports(inventory, paths):
    expected = {key: len(cases) for key, cases in read_cases(inventory).items()}
    passes = {key: 0 for key in expected}
    failed = set()
    for path in paths:
        for key, cases in read_cases(path).items():
            if key not in expected:
                raise ValueError(f"Unexpected example in {path}: {key}")
            if len(cases) > expected[key]:
                raise ValueError(
                    f"Unexpected duplicate example identity in {path}: {key}"
                )
            passed = 0
            for case in cases:
                if case.find("failure") is not None or case.find("error") is not None:
                    failed.add(key)
                elif case.find("skip") is None and case.find("skipped") is None:
                    passed += 1
            passes[key] = max(passes[key], passed)

    uncovered = {key for key, count in expected.items() if passes[key] < count}
    for key in sorted(failed | uncovered):
        reason = "failed on a runner" if key in failed else "never passed on any runner"
        print(f"{key[0]}: {key[1]}: {reason}")
    missing = sum(expected[key] - passes[key] for key in uncovered)
    print(
        f"{sum(expected.values())} examples, {len(failed)} failed, {missing} without passing coverage"
    )
    return 1 if failed or uncovered else 0


def main():
    parser = argparse.ArgumentParser(
        description="Require every ShellSpec example to pass on at least one main runner."
    )
    parser.add_argument("--inventory", required=True, type=Path)
    parser.add_argument("reports", nargs="+", type=Path)
    args = parser.parse_args()
    try:
        return check_reports(args.inventory, args.reports)
    except (OSError, ValueError, ET.ParseError) as error:
        print(f"Invalid ShellSpec coverage evidence: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
