#!/bin/sh
# struo input "../notes.txt"
# struo output "../dist/bundle.txt"
# struo cwd ".."

mkdir -p dist
sort notes.txt > dist/bundle.txt
