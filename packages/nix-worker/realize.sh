#!/bin/bash
set -euf -o pipefail

if [[ $# -lt 4 ]]; then
    printf 'usage: struo-nix-realize STORE_EXPORT DERIVATION OUTPUT SYSTEM [--portable|--export [PREREQUISITE_EXPORT...]]\n' >&2
    exit 2
fi
bundle=$1 drv=$2 output=$3 system=$4
shift 4
legacy=false
if (( $# == 0 )); then legacy=true; fi
mode=${1:---portable}
if (( $# )); then shift; fi
case "$mode" in
    --portable|--export) ;;
    *) exit 2 ;;
esac
scratch=$(mktemp -d)
cleanup() {
    find "$scratch" -type d -exec chmod u+w {} +
    rm -rf -- "$scratch"
}
trap cleanup EXIT
mkdir "$scratch/config"
export NIX_CONF_DIR="$scratch/config" NIX_USER_CONF_FILES=/dev/null NIX_CONFIG=

nix_store() {
    bwrap --unshare-net --dev-bind / / -- nix-store \
        --store "local?root=$scratch/store" \
        --option build-users-group '' \
        --option sandbox true \
        --option system "$system" \
        --option extra-platforms '' \
        --option substituters '' \
        --option builders '' \
        --option require-sigs false \
        --option max-jobs 1 \
        --option cores 1 \
        "$@"
}

nix_store --import < "$bundle" >&2
for prerequisite in "$@"; do
    nix_store --import < "$prerequisite" >&2
done
outputs=$(nix_store --query --outputs "$drv")
if [[ $mode = --portable ]] && ! grep -Fxq -- "$output" <<< "$outputs"; then
    printf 'Requested output is not declared by %s: %s\n' "$drv" "$output" >&2
    exit 1
fi
readarray -t paths <<< "$outputs"
checked=("${paths[@]}")
if "$legacy"; then checked=("$output"); fi
for path in "${checked[@]}"; do
    if nix_store --check-validity "$path" 2>/dev/null; then
        printf 'Store export already contains an output of %s: %s\n' "$drv" "$path" >&2
        exit 1
    fi
done

references=$(nix_store --query --references "$drv")
for dependency in $references; do
    case "$dependency" in
        *.drv)
            needed=$(nix_store --query --outputs "$dependency")
            for path in $needed; do
                if ! nix_store --check-validity "$path"; then
                    printf 'Missing realized prerequisite of %s: %s\n' "$drv" "$path" >&2
                    exit 1
                fi
            done
            ;;
    esac
done

nix_store --realise "$drv" >&2
if [[ $mode = --export ]]; then
    closure=$(nix_store --query --requisites "${paths[@]}")
    readarray -t closure_paths <<< "$closure"
    nix_store --export "${closure_paths[@]}"
    exit
fi
references=$(nix_store --query --references "$output")
if [[ -n $references ]]; then
    printf 'Nix output is not relocatable: %s still refers to store paths\n%s\n' "$output" "$references" >&2
    exit 1
fi
nix_store --dump "$scratch/store/nix/store/${output##*/}" | xz -1 -c
