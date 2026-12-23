def targets():
    genrule(
        name = "mode_file",
        outs = ["mode.txt"],
        cmd = select({
            "opt_linux": "echo opt-linux > $@",
            "opt": "echo opt > $@",
            "default": "echo fast > $@",
        }) + select({
            "lto_on": " && echo lto >> $@",
            "default": "",
        }),
    )
