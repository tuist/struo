import re, sys
path, keep = sys.argv[1], set(sys.argv[2:])
head, body = open(path).read().split("\njobs:\n")
blocks = re.split(r"(?m)^(?=  [\w-]+:\s*$)", body)
kept = [b for b in blocks if (m := re.match(r"  ([\w-]+):", b)) and m[1] in keep]
assert len(kept) == len(keep), keep
open(path, "w").write(head + "\njobs:\n" + "".join(kept))
