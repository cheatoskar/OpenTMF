#!/usr/bin/env bash
# Opens the management page of an OpenTMF server from your own computer (Linux, macOS). Guide: docs/SERVER.md
#
#   ./panel.sh <user>@<server>          opens the page; leave this window open, Ctrl+C ends it
#   ./panel.sh <user>@<server> code     prints a new one-time code first (asks for sudo on the server)
#   ./panel.sh <user>@<server> --url    prints the address of the page instead of opening a browser
#
# It only uses your own ssh, with its keys, questions and check of the server. Nothing is stored. Options for ssh, such as
# another port, belong into ~/.ssh/config.
set -euo pipefail

usage() { sed -n '2,6p' "$0" | sed 's/^# \{0,1\}//'; exit 2; }
fail() { echo "Error: $*" >&2; exit 1; }

target=${1:-}
[ -n "$target" ] || usage
# ssh would take it for an option.
case "$target" in -*) usage ;; esac
code='' browser=1
for word in "${@:2}"; do
    case "$word" in
        code) code=1 ;;
        --url) browser='' ;;
        *) usage ;;
    esac
done
command -v ssh >/dev/null || fail "ssh is missing"

listens() { (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null; }

port=''
for p in $(seq 23680 23699); do
    if ! listens "$p"; then port=$p; break; fi
done
[ -n "$port" ] || fail "no free port between 23680 and 23699"

if [ -n "$code" ]; then
    ssh -t -- "$target" sudo /opt/opentmf/opentmf-server --tell /run/opentmf code
fi

url="http://127.0.0.1:$port/"

# "HTTP/1.1 200" from the page itself; ssh listens before the way to the server is open.
answers() {
    local line=''
    exec 3<>"/dev/tcp/127.0.0.1/$port" || return 1
    printf 'GET / HTTP/1.1\r\nHost: 127.0.0.1:%s\r\n\r\n' "$port" >&3
    IFS= read -r -t 5 line <&3 || true
    exec 3>&-
    [[ "$line" == "HTTP/1.1 200"* ]]
}

show() {
    # Long enough to type a password.
    for _ in $(seq 1 600); do
        if (answers) 2>/dev/null; then
            echo "The page is open at $url"
            echo "Leave this window open. Ctrl+C ends the connection."
            if [ -n "$browser" ]; then
                if command -v xdg-open >/dev/null; then xdg-open "$url" >/dev/null 2>&1
                elif command -v open >/dev/null; then open "$url"
                fi || true
            fi
            return
        fi
        sleep 0.5
    done
}

show &
shower=$!
trap 'kill "$shower" 2>/dev/null || true' EXIT
# In the foreground, so that it can ask for a password or about a new server.
ssh -N -o ExitOnForwardFailure=yes -L "127.0.0.1:$port:127.0.0.1:23680" -- "$target" || fail "the connection has ended (ssh said why above)"
