def targets():
    genrule(
        name = "greet",
        outs = ["greet.sh"],
        cmd = "exit 1",
        cmd_bash = "words=(hello world); printf '#!/bin/sh\\necho %s %s\\n' $${words[@]} > $@",
        executable = True,
    )

    genrule(
        name = "message",
        tools = ["./greet"],
        outs = ["message.txt"],
        cmd_bash = "$(location ./greet) > $@",
    )
