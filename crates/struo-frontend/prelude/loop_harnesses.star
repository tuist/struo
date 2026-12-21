# Agent harnesses for `loop` steps, available in every struo.star. Each
# turns one agent CLI into the generic `agent(...)` record: the program and
# arguments Struo runs in the agent sandbox, and the upstream through which
# the step proxy adds the model credential.

_LOOP_AGENT_TASK = "{prompt}\n\nThe task data is the JSON file {request}. When you are done, write your result to {output} as JSON matching the JSON Schema in {output_schema}, and write nothing else there."

_LOOP_PROXY_ONLY_KEY = "struo-proxy-adds-the-credential"

def amp(prompt, model = None, timeout_seconds = 3600):
    return agent(
        harness = "amp",
        program = "amp",
        args = ["-x", _LOOP_AGENT_TASK],
        env = {
            "AMP_URL": "{upstream:amp}",
            "AMP_API_KEY": "sgamp_" + _LOOP_PROXY_ONLY_KEY,
            "AMP_SKIP_UPDATE_CHECK": "1",
        },
        prompt = prompt,
        model = model,
        pins_model = False,
        upstreams = [
            upstream(
                name = "amp",
                url = "https://ampcode.com",
                header = "Authorization",
                value = "Bearer {secret}",
                secret = secret("amp", sources = [secret_from_user_config(), secret_from_env("AMP_API_KEY")]),
                methods = ["GET", "POST", "PUT", "PATCH", "DELETE"],
                path_prefixes = ["/"],
            ),
        ],
        read_only = ["{which:amp}", "{which_root:amp}"],
        timeout_seconds = timeout_seconds,
    )

def claude(prompt, model = None, timeout_seconds = 3600):
    args = ["-p", _LOOP_AGENT_TASK, "--permission-mode", "bypassPermissions", "--output-format", "text"]
    if model != None:
        args += ["--model", "{model}"]
    return agent(
        harness = "claude",
        program = "claude",
        args = args,
        env = {
            "ANTHROPIC_BASE_URL": "{upstream:anthropic}",
            "ANTHROPIC_API_KEY": _LOOP_PROXY_ONLY_KEY,
            "DISABLE_AUTOUPDATER": "1",
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
        },
        prompt = prompt,
        model = model,
        pins_model = True,
        upstreams = [
            upstream(
                name = "anthropic",
                url = "https://api.anthropic.com",
                header = "x-api-key",
                value = "{secret}",
                secret = secret("anthropic", sources = [secret_from_user_config(), secret_from_env("ANTHROPIC_API_KEY")]),
                methods = ["GET", "POST"],
                path_prefixes = ["/v1/"],
            ),
        ],
        read_only = ["{which:claude}", "{which_root:claude}"],
        timeout_seconds = timeout_seconds,
    )
