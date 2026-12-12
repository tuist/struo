def _run(python, identifier, args, inputs, outputs, ordered = False, clean_paths = [], cacheable = True):
    run_action(
        argv = [python, "command.py"] + args,
        identifier = identifier,
        inputs = ["command.py"] + inputs,
        outputs = outputs,
        clean_paths = clean_paths,
        cacheable = cacheable,
        depends_on_prior_actions = ordered,
        sandbox = "off",
        timeout_ms = 60000,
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

def _recovering(_ctx):
    python = host_env("SPEC_PYTHON3")
    shared = declare_output("shared.txt")
    derived = declare_output("derived.txt")
    held = declare_output("hold.txt")
    held_started = declare_output("hold.started")
    dropped = declare_output("dropped.txt")
    sibling = declare_output("sibling.txt")
    sibling_started = declare_output("sibling.started")
    fast = declare_output("fast.txt")
    consumer = declare_output("consumer.txt")

    _run(python, "old", ["emit", shared, "old"], [], [shared])
    _run(python, "derive", ["derive", "runs.log", derived, shared], [shared], [derived])
    _run(python, "new", ["emit", shared, "new"], [], [shared], clean_paths = [shared])
    _run(python, "hold", ["hold", "hold.gate", held, "hold", "product", held_started],
         ["hold.gate", "round.input"], [held, held_started])
    _run(python, "drop", ["emit", dropped, "dropped"], ["round.input"], [dropped],
         clean_paths = [derived], cacheable = False)
    _run(python, "sibling", ["read_twice", "sibling.gate", sibling_started, sibling, shared, "round.input"],
         [shared, "sibling.gate", "round.input"], [sibling, sibling_started])
    _run(python, "fast", ["hold", "fast.gate", fast, "fast"], ["fast.gate", "round.input"], [fast])
    _run(python, "consume", ["assemble", consumer, derived, "round.input"],
         [derived, "round.input"], [consumer])
    return {}

def _rolling(_ctx):
    return _build(False)

def _ordered(_ctx):
    return _build(True)

rolling_actions = target_kind(attrs = [], capabilities = [capability("build", ["default"])], impl = _rolling)
ordered_actions = target_kind(attrs = [], capabilities = [capability("build", ["default"])], impl = _ordered)
recovering_actions = target_kind(attrs = [], capabilities = [capability("build", ["default"])], impl = _recovering)
