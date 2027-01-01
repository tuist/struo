actions = []

def run_action(**kwargs):
    actions.append(kwargs)

def finish(ctx):
    selected = json.decode(ctx["artifacts"][ctx["inputs"][0]]["text"])
    if selected not in [["north"], ["south"], ["north", "south"]]:
        fail("Enter at least one item in either list")
    for name in selected:
        run_action(name = name, argv = ["sort"], inputs = {"source": "data/" + name + ".txt"}, outputs = [name + ".sorted"])
    merged = selected[0] + ".sorted"
    if len(selected) == 2:
        merged = "merged"
        run_action(name = "merge", argv = ["merge"], inputs = {"left": "north.sorted", "right": "south.sorted"}, outputs = [merged])
    run_action(name = "catalog", argv = ["unique"], inputs = {"merged": merged}, outputs = ctx["outputs"])
