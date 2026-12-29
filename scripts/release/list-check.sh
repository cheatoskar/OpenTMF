# For the build scripts: is a list of public servers (OPENTMF_LIST, read by crates/tmf-mp/src/listing.rs) built in?
list_warning() {
    [ -z "${OPENTMF_LIST:-}" ] || return 0
    echo "WARNING: OPENTMF_LIST is not set. These programs know NO list of public servers; do not release them." >&2
    [ -z "${GITHUB_ACTIONS:-}" ] || echo "::warning::OPENTMF_LIST is not set: the programs know no list of public servers"
}

list_embedded() { # <program>...
    [ -n "${OPENTMF_LIST:-}" ] || return 0
    local f
    for f in "$@"; do
        grep -aqF -- "$OPENTMF_LIST" "$f" || { echo "$f: OPENTMF_LIST is set, but not in the program" >&2; return 1; }
    done
}
