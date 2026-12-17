def _orders():
    out = []
    for order in ["postorder", "preorder", "topological"]:
        bottom = depset(["b"], order = order)
        left = depset(["l"], order = order, transitive = [bottom])
        right = depset(["r"], order = order, transitive = [bottom])
        top = depset(["t"], order = order, transitive = [left, right])
        out.append(order + "=" + ",".join(top.to_list()))
    return " ".join(out)

def listing(name):
    """Writes what the package declared so far, once however often it is called."""
    if native.existing_rule(name) != None:
        return
    rules = ",".join(sorted(native.existing_rules().keys()))
    files = ",".join(native.glob(["data/*"], exclude_directories = 0))
    native.genrule(
        name = name,
        outs = [name + ".txt"],
        cmd = "echo '%s %s files=%s rules=%s' > $@" % (native.package_name(), _orders(), files, rules),
    )
