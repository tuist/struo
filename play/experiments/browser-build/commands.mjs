const lines = (files, path) => new TextDecoder().decode(files.get(path)).split("\n")
  .map(line => line.trim()).filter(Boolean);

export const commands = Object.assign(Object.create(null), {
  scan: ({ files }) => ({ files: { "scan.json": JSON.stringify(["north", "south"].filter(name => lines(files, name).length)) } }),
  sort: ({ files }) => ({ files: { sorted: lines(files, "source").sort().join("\n") } }),
  merge: ({ files }) => ({ files: { merged: [...lines(files, "left"), ...lines(files, "right")].sort().join("\n") } }),
  unique: ({ files }) => ({ files: { "catalog.txt": [...new Set(lines(files, "merged"))].join("\n") } }),
});
