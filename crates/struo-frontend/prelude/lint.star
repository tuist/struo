def _lint_paths(ctx):
    directory = ctx["build_dir"] + "/lint"
    return {
        "directory": directory,
        "sarif": directory + "/report.sarif",
        "native": directory + "/native-results.json",
        "results": directory + "/lint_results.json",
    }

def _lint_provider(ctx, analyzer, paths, inputs, command, native_results, target_kind):
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": target_kind,
        "affected_inputs": inputs,
        "lint_info": {
            "schema": "struo.lint_info.v1",
            "target": ctx["label"]["id"],
            "analyzer": {
                "type": analyzer,
                "display_name": analyzer,
                "metadata": {},
            },
            "command": command,
            "outputs": {
                "sarif": paths["sarif"],
                "results": paths["results"],
                "native_results": native_results,
                "logs": [],
            },
            "scope": {
                "requested": glob(ctx["srcs"]),
            },
            "execution": {
                "cacheable": True,
                "run_from_workspace_root": True,
            },
            "metadata": {},
        },
    }
