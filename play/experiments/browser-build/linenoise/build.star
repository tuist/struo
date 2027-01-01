def compile_objects(paths):
    objects = []
    for path in paths:
        name = path[4:-2]
        genrule(
            name = name,
            srcs = [path, "src/linenoise.h"],
            cmd = "gcc -Os -c $(location " + path + ") -o $@",
            outs = [name + ".o"],
        )
        objects.append("./" + name)
    return objects
