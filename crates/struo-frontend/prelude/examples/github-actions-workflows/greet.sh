#!/bin/sh
set -eu
if [ "$1" = "--check" ]; then
  exec sh -n "$0"
fi
echo "Hello, $1"
