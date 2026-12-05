def _run(python, identifier, args, inputs, outputs, ordered = False):
    run_action(
        argv = [python, "command.py"] + args,
        identifier = identifier,
        inputs = ["command.py"] + inputs,
        outputs = outputs,
        depends_on_prior_actions = ordered,
        sandbox = "off",
        timeout_ms = 30000,
    )

def _build(ordered):
    python = host_env("SPEC_PYTHON3")
    mode = host_env("ROLLING_FIXTURE_MODE")
    slow = declare_output("slow.txt")
    fast = declare_output("fast.txt")
    next = declare_output("next.txt")
    slow_started = declare_output("slow.started")
    next_started = declare_output("next.started")
    product = declare_output("sample.txt")

    _run(python, "slow", ["hold", "slow.gate", slow, "slow", mode, slow_started],
         ["slow.gate"], [slow, slow_started])
    _run(python, "fast", ["hold", "fast.gate", fast, "fast"],
         ["fast.gate"], [fast])
    if mode == "cancel":
        _run(python, "next", ["hold", "slow.gate", next, "next", mode, next_started],
             ["slow.gate"], [next, next_started], ordered = ordered)
    else:
        _run(python, "next", ["next", "next.input", next, next_started, mode],
             ["next.input"], [next, next_started], ordered = ordered)
    _run(python, "assemble", ["assemble", product, slow, fast, next],
         [slow, fast, next], [product], ordered = True)
    return {}

def _rolling(_ctx):
    return _build(False)

def _ordered(_ctx):
    return _build(True)

rolling_actions = target_kind(attrs = [], capabilities = [capability("build", ["default"])], impl = _rolling)
ordered_actions = target_kind(attrs = [], capabilities = [capability("build", ["default"])], impl = _ordered)
