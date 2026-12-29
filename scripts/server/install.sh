#!/usr/bin/env bash
# Sets up an OpenTMF server on Linux with systemd (x86_64 and ARM64). Guide: docs/SERVER.md
#
#   sudo ./install.sh install <opentmf-server> [<server.toml>]
#                                                  first setup, prints the one-time code that makes you the owner
#   sudo ./install.sh update <opentmf-server>      replaces the program; tracks and settings stay
#   sudo ./install.sh back                         takes the program from before the last update again
#   sudo ./install.sh check                        whether program, service and port are as they should be
#   sudo ./install.sh code                         prints a new one-time code (10 minutes)
#   sudo ./install.sh status                       what is going on, and who is there
#   sudo ./install.sh add-tracks <file>...         copies tracks into its folder
#   sudo ./install.sh tracks | read-tracks         lists the tracks | looks into their folder again
#   sudo ./install.sh next | restart | end         next track | the race starts again | ends the race
#   sudo ./install.sh transfer <old> <new>         hands name and rights of a lost key over to a new one
#   sudo ./install.sh off | on                     stops it, also for the next start of the machine | starts it again
#   sudo ./install.sh uninstall [--all]            removes program and service; --all: also tracks, settings and key
#
# More servers on one machine, each with its own port, user, folders and limits: a name before the command, like
#   sudo ./install.sh --name football install <opentmf-server> football.toml
#   sudo ./install.sh --name football status
#
# The public list, a service of its own that few people need (docs/PUBLIC-SERVER.md):
#   sudo ./install.sh list-install <opentmf-list> [<public address of this machine>]
#   sudo ./install.sh list-update <opentmf-list> | list-back | list-check
#   sudo ./install.sh list-key                     the key that games and servers know the list by
#   sudo ./install.sh list-uninstall [--all]       --all: also the key; a new list is another one for every game
#
# <opentmf-server> and <opentmf-list> are the program files for this machine. This script downloads nothing and changes
# no firewall.
#
# What it creates:
#   user opentmf                                   no login, no home, owns only the data folder
#   /opt/opentmf/opentmf-server                    the program, belongs to root
#   /var/lib/opentmf/{server.toml,tracks}          settings and tracks
#   /etc/systemd/system/opentmf-server.service     the service
#   /etc/systemd/system/opentmf.slice              what all of them together may use of this machine
#   /etc/systemd/journald@opentmf.conf             a log of its own, at most 50 MB: journalctl --namespace=opentmf
# and the same with the name opentmf-list for the list, with opentmf-football for a server called football. All share the log
# and the slice.
set -euo pipefail

LOG="journalctl --namespace=opentmf"
# User and folders of the server that is meant, its service, and how it is called on the command line.
WHO=opentmf UNIT=opentmf-server CALL="sudo ./install.sh"

fail() { echo "Error: $*" >&2; exit 1; }

need_root() { [ "$(id -u)" -eq 0 ] || fail "run this with sudo"; }

need_systemd() {
    command -v systemctl >/dev/null || fail "this system has no systemd; use the container instead (docs/SERVER.md)"
    command -v runuser >/dev/null || fail "runuser is missing (package util-linux)"
}

installed() { [ -e "/etc/systemd/system/$1.service" ]; }

need_server() { installed "$UNIT" || fail "it is not installed yet; use: $CALL install <opentmf-server>"; }

pick_server() {
    [[ $1 =~ ^[a-z][a-z0-9]{0,15}$ ]] || fail "a name has at most 16 letters a-z and digits"
    [ "$1" != list ] && [ "$1" != server ] || fail "the name $1 is taken"
    WHO=opentmf-$1 UNIT=opentmf-$1 CALL="sudo ./install.sh --name $1"
}

# From standard input: the UDP port in the settings.
port_in() { sed -n '/^\[/q; s/^port *= *\([0-9]\{1,5\}\).*/\1/p' | head -n 1; }

port() {
    local p
    p=$(as "$WHO" cat "/var/lib/$WHO/server.toml" 2>/dev/null | port_in) || true
    echo "${p:-23600}"
}

# $1: file with settings, may be empty. Settings of an earlier installation count more. Before anything is changed.
port_to_be() {
    local p=''
    if id "$WHO" >/dev/null 2>&1 && as "$WHO" test -f "/var/lib/$WHO/server.toml"; then
        port
        return
    fi
    [ -z "$1" ] || p=$(port_in < "$1") || true
    echo "${p:-23600}"
}

# $1: port, then the protocols
need_free() {
    local port=$1 p
    shift
    for p in "$@"; do
        [ -z "$(sockets "$p" "$port")" ] || fail "another program on this machine uses $p port $port already; nothing was changed"
    done
}

# The file has to be a Linux program for this processor.
check_program() {
    local file=${1:-} machine want
    [ -n "$file" ] || fail "name the program file"
    [ -f "$file" ] || fail "$file does not exist"
    [ "$(head -c 4 "$file" | od -An -tx1 | tr -d ' \n')" = 7f454c46 ] || fail "$file is no Linux program"
    machine=$(od -An -tx1 -j18 -N2 "$file" | tr -d ' \n')
    case "$(uname -m)" in
        x86_64) want=3e00 ;;
        aarch64 | arm64) want=b700 ;;
        *) fail "this processor ($(uname -m)) is not supported" ;;
    esac
    [ "$machine" = "$want" ] || fail "$file was built for another processor than $(uname -m)"
}

# $1: the file, $2: its place
put_program() {
    install -d -o root -g root -m 0755 "$(dirname "$2")"
    # For `back`; the same program once more is no other version.
    if [ -e "$2" ] && ! cmp -s "$1" "$2"; then
        cp -p "$2" "$2.old"
    fi
    # A new file and a rename: the running program is never half written.
    install -o root -g root -m 0755 "$1" "$2.new"
    mv -f "$2.new" "$2"
}

# $1: the program, $2: its service. The next `back` returns to the newer one.
go_back() {
    [ -e "$1.old" ] || fail "there is no earlier program"
    mv -f "$1" "$1.new"
    mv -f "$1.old" "$1"
    mv -f "$1.new" "$1.old"
    systemctl restart "$2"
}

# $1: udp or tcp, $2: port. The numbers of the sockets that are open there. Asks the kernel, for not every system has ss.
sockets() {
    local state=07
    [ "$1" = udp ] || state=0A
    { cat "/proc/net/$1" "/proc/net/${1}6" 2>/dev/null || true; } | awk -v p=":$(printf %04X "$2")" -v s="$state" 'substr($2, length($2) - 4) == p && $4 == s { print $10 }'
}

# $1: udp or tcp, $2: port, $3: the service that has to be the one behind it
listens() {
    local pid n
    pid=$(systemctl show -p MainPID --value "$3")
    [ "${pid:-0}" != 0 ] || return 1
    for n in $(sockets "$1" "$2"); do
        ! find "/proc/$pid/fd" -lname "socket:\\[$n\\]" 2>/dev/null | grep -q . || return 0
    done
    return 1
}

# $1: the program, $2: its service, $3: port, then the protocols. Fails when something is not as it should be.
check() {
    local program=$1 unit=$2 port=$3 bad=0 p version
    shift 3
    # A service that ends at once is still "active" for a moment.
    sleep 3
    line() { printf '  %-9s %s\n' "$1" "$2"; }
    echo
    echo "Check of $unit:"
    # Never as root, like the service itself.
    if version=$(as "$(basename "$(dirname "$program")")" "$program" --version 2>&1); then
        line program "ok, $version, checksum $(sha256sum "$program" | cut -c1-16)"
    else
        line program "DOES NOT RUN on this machine: $version"
        bad=1
    fi
    if systemctl is-active --quiet "$unit"; then
        line service "ok, running, $(systemctl is-enabled "$unit" 2>/dev/null || true) for the next start of the machine, restarts so far: $(systemctl show -p NRestarts --value "$unit")"
    else
        line service "NOT RUNNING; see: $LOG -u $unit -n 30"
        bad=1
    fi
    for p in "$@"; do
        if listens "$p" "$port" "$unit"; then
            line "$p $port" "ok, open on this machine; whether the firewalls let players in only shows from elsewhere"
        else
            line "$p $port" "NOT OPEN$([ -z "$(sockets "$p" "$port")" ] || echo ", another program has it")"
            bad=1
        fi
    done
    return $bad
}

check_server() {
    check "/opt/$WHO/opentmf-server" "$UNIT" "$(port)" udp && return
    echo "The way back: $CALL back (to the program before), or $CALL uninstall (tracks and settings stay)."
    return 1
}

check_list() {
    check /opt/opentmf-list/opentmf-list opentmf-list 23610 udp tcp && return
    echo "The way back: sudo ./install.sh list-back (to the program before), or list-uninstall (the key stays)."
    return 1
}

make_user() {
    if id "$1" >/dev/null 2>&1; then
        [ "$(getent passwd "$1" | cut -d: -f6)" = "/var/lib/$1" ] || fail "there is a user $1 already who is not of this script"
        return
    fi
    useradd --system --user-group --no-create-home --home-dir "/var/lib/$1" --shell "$(command -v nologin || echo /bin/false)" "$1"
}

# Whatever lies in a data folder belongs to its service, so it is written with the rights of the service, never as root.
as() {
    local user=$1
    shift
    (cd / && exec runuser -u "$user" -- "$@")
}

# A short command to the running server.
tell() { as "$WHO" "/opt/$WHO/opentmf-server" --tell "/run/$WHO" "$@"; }

make_data_folder() {
    [ ! -L "/var/lib/$1" ] || fail "/var/lib/$1 is a link; put a real folder there"
    install -d -o "$1" -g "$1" -m 0700 "/var/lib/$1"
}

make_tracks_folder() {
    local dir=/var/lib/$WHO/tracks
    [ ! -L "$dir" ] || fail "$dir is a link; put a real folder there"
    as "$WHO" mkdir -p -m 0700 "$dir"
}

# From standard input. noclobber: only ever a new file.
new_file() { as "$WHO" sh -c 'umask 077; set -C; cat > "$1"' sh "$1"; }

# $1: settings to begin with, may be empty
write_settings() {
    local file=/var/lib/$WHO/server.toml
    [ ! -L "$file" ] || fail "$file is a link; put the file itself there"
    if [ -e "$file" ]; then
        [ -z "$1" ] || echo "The settings of the earlier installation stay: $file"
        return
    fi
    if [ -n "$1" ]; then
        tr -d '\r' < "$1" | new_file "$file"
        return
    fi
    new_file "$file" <<'EOF'
# All settings with explanations: /opt/opentmf/opentmf-server --example
name = "OpenTMF"
port = 23600
tracks_folder = "tracks"

[web]
enabled = true
address = "127.0.0.1"
port = 23680
EOF
}

# What both services have in common: they see their own program, their own folder and the libraries of the system, nothing
# else of this machine; they cannot take memory or time from its other services; and their log cannot push out the others.
fence() {
    local name=$1 memory=$2 tasks=$3
    cat <<EOF
User=$name
Group=$name
WorkingDirectory=/var/lib/$name
Slice=opentmf.slice
Restart=on-failure
RestartSec=5
TimeoutStopSec=10

LogNamespace=opentmf
LogRateLimitIntervalSec=30s
LogRateLimitBurst=300

MemoryMax=$memory
MemorySwapMax=0
OOMScoreAdjust=500
TasksMax=$tasks
CPUQuota=100%
CPUWeight=50
IOWeight=50
LimitNOFILE=1024
LimitCORE=0

# An empty file system, read-only, with a few folders put in. A program built on this machine needs the libraries.
# Not together with ProtectSystem=strict, which brings all folders of the machine back.
TemporaryFileSystem=/:ro
BindReadOnlyPaths=/opt/$name /usr -/lib -/lib64 -/etc/ld.so.cache -/etc/resolv.conf -/etc/hosts -/etc/nsswitch.conf
BindPaths=/var/lib/$name
MountAPIVFS=true
ProtectHome=true
PrivateTmp=true
PrivateDevices=true
UMask=0077

NoNewPrivileges=true
CapabilityBoundingSet=
AmbientCapabilities=
RestrictSUIDSGID=true
RestrictNamespaces=true
RestrictRealtime=true
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
LockPersonality=true
MemoryDenyWriteExecute=true
KeyringMode=private
RemoveIPC=true
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectKernelLogs=true
ProtectControlGroups=true
ProtectClock=true
ProtectHostname=true
ProtectProc=invisible
SystemCallArchitectures=native
SystemCallFilter=@system-service
SystemCallFilter=~@privileged @resources
EOF
    # At a cloud provider this network answers with the machine's own credentials; no player comes from there. Where the
    # name server has such an address too, names could not be looked up any more.
    grep -Eqs '^nameserver +169\.254\.' /etc/resolv.conf || echo 'IPAddressDeny=169.254.0.0/16'
}

# All services of this script share these, however many there are, so that they cannot crowd out the others of this machine.
put_slice() {
    cat > /etc/systemd/system/opentmf.slice <<'EOF'
[Unit]
Description=Everything of OpenTMF together

[Slice]
CPUQuota=100%
CPUWeight=20
IOWeight=20
MemoryMax=1G
MemorySwapMax=0
TasksMax=512
EOF
    chmod 0644 /etc/systemd/system/opentmf.slice
}

put_unit() {
    put_slice
    cat > /etc/systemd/journald@opentmf.conf <<'EOF'
[Journal]
SystemMaxUse=50M
RuntimeMaxUse=20M
MaxRetentionSec=1month
EOF
    cat > "/etc/systemd/system/$1.service"
    chmod 0644 /etc/systemd/journald@opentmf.conf "/etc/systemd/system/$1.service"
    systemctl daemon-reload
}

write_unit() {
    {
        cat <<EOF
[Unit]
Description=OpenTMF server ($WHO)
Wants=network-online.target
After=network-online.target opentmf-list.service

[Service]
ExecStart=/opt/$WHO/opentmf-server /var/lib/$WHO/server.toml
# Holds the one-time code while there is one, and the socket for the short commands.
RuntimeDirectory=$WHO
RuntimeDirectoryMode=0700
BindPaths=/run/$WHO
EOF
        fence "$WHO" 512M 128
        printf '\n[Install]\nWantedBy=multi-user.target\n'
    } | put_unit "$UNIT"
}

# $1: the address players reach this machine at, may be empty
write_list_unit() {
    {
        cat <<EOF
[Unit]
Description=OpenTMF list of servers
Wants=network-online.target
After=network-online.target

[Service]
ExecStart=/opt/opentmf-list/opentmf-list /var/lib/opentmf-list${1:+ --here $1}
EOF
        fence opentmf-list 192M 320
        printf '\n[Install]\nWantedBy=multi-user.target\n'
    } | put_unit opentmf-list
}

read_code() {
    # The folder belongs to the server's user: only a plain file is read, and only what looks like a code.
    { [ -f "$1" ] && [ ! -L "$1" ] && head -c 64 "$1" | grep -Ex '[a-z0-9]{4}(-[a-z0-9]{4}){2}'; } || true
}

# "first": the code of a server without an owner. Otherwise asks the running server for a new one. The code comes in a file
# that only root and the server can read; it never stands in the journal.
print_code() {
    local file=/run/$WHO/one-time-code old='' code='' valid='until it is used'
    if [ "${1:-}" != first ]; then
        systemctl is-active --quiet "$UNIT" || fail "the server is not running; see: $LOG -u $UNIT -n 30"
        old=$(read_code "$file")
        valid='for 10 minutes'
        # Older systemd versions call the option --kill-who.
        systemctl kill --kill-whom=main -s USR1 "$UNIT" 2>/dev/null || systemctl kill --kill-who=main -s USR1 "$UNIT"
    fi
    for _ in $(seq 1 20); do
        sleep 0.5
        code=$(read_code "$file")
        if [ -n "$code" ] && [ "$code" != "$old" ]; then
            echo "One-time code, valid $valid: $code"
            return
        fi
    done
    fail "the server gave no code; see: $LOG -u $UNIT -n 30"
}

# $1: port, then the protocols
print_ports() {
    local port=$1 p
    shift
    cat <<EOF

Open port $port ($*) for the players, in BOTH places:
  1. In the firewall on your provider's website. Oracle Cloud: Networking > Virtual cloud networks > your network >
     Security Lists > Add Ingress Rules: source 0.0.0.0/0, destination port $port, one rule for each protocol.
  2. On this machine:
EOF
    for p in "$@"; do
        if command -v ufw >/dev/null && ufw status 2>/dev/null | grep -q '^Status: active'; then
            echo "       sudo ufw allow $port/$p"
        elif command -v firewall-cmd >/dev/null && firewall-cmd --state >/dev/null 2>&1; then
            echo "       sudo firewall-cmd --permanent --add-port=$port/$p && sudo firewall-cmd --reload"
        else
            echo "       sudo iptables -I INPUT -p $p --dport $port -j ACCEPT"
            cat <<'EOF'
       (Oracle's Ubuntu images: "sudo netfilter-persistent save" makes it last. It stores ALL rules in force at that
        moment, also those another service has set only for a while. So look first at what is new:
          sudo iptables-save | diff firewall-before.txt -
        firewall-before.txt comes from step 2 of PUBLIC-SERVER.md.)
EOF
        fi
    done
}

print_page() {
    as "$WHO" grep -qsx 'port = 23680' "/var/lib/$WHO/server.toml" || return 0
    cat <<'EOF'

Do NOT open port 23680. To reach the management page, run this on your own computer (scripts/server, next to this one):
       panel <user>@<address of this server>          Windows
       ./panel.sh <user>@<address of this server>     Linux, macOS
  It opens the page in your browser; log in with the one-time code. Without the script:
       ssh -N -L 23680:127.0.0.1:23680 <user>@<address of this server>     then http://127.0.0.1:23680
EOF
}

is_address() { [[ $1 =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ || ( $1 =~ ^[0-9a-fA-F:]+$ && $1 == *:*:* ) ]]; }

# The log and the slice belong to all services and go with the last one.
drop_shared() {
    local left
    for left in /etc/systemd/system/opentmf-*.service; do
        [ ! -e "$left" ] || return 0
    done
    systemctl stop systemd-journald@opentmf.socket systemd-journald-varlink@opentmf.socket systemd-journald@opentmf.service 2>/dev/null || true
    systemctl stop opentmf.slice 2>/dev/null || true
    rm -f /etc/systemd/journald@opentmf.conf /etc/systemd/system/opentmf.slice
    systemctl daemon-reload
    rm -rf /var/log/journal/*.opentmf /run/log/journal/*.opentmf /run/systemd/journal.opentmf
}

# $1: service, $2: its user and folder, $3: "--all" or empty, $4: its program
drop_service() {
    [ -z "$3" ] || [ "$3" = --all ] || fail "'$3' is unknown; --all also removes the data"
    systemctl disable --now "$1" 2>/dev/null || true
    rm -f "/etc/systemd/system/$1.service"
    systemctl daemon-reload
    systemctl reset-failed "$1" 2>/dev/null || true
    rm -f "/opt/$2/$4" "/opt/$2/$4.old"
    rmdir "/opt/$2" 2>/dev/null || true
    drop_shared
    if [ "$3" = --all ]; then
        rm -rf "/var/lib/$2"
        if id "$2" >/dev/null 2>&1; then
            userdel "$2"
        fi
        echo "Removed, with all data and the user $2."
    else
        echo "Removed. The data is still in /var/lib/$2 and belongs to the user $2; with --all both go too."
    fi
}

if [ "${1:-}" = --name ]; then
    pick_server "${2:-}"
    shift 2
fi

case "${1:-}" in
    install)
        need_root
        need_systemd
        check_program "${2:-}"
        ! installed "$UNIT" || fail "it is already installed; use: $CALL update <opentmf-server>"
        [ -z "${3:-}" ] || [ -f "$3" ] || fail "$3 does not exist"
        [ -n "${3:-}" ] || [ "$WHO" = opentmf ] || fail "name the settings too: a second server needs a port of its own"
        need_free "$(port_to_be "${3:-}")" udp
        make_user "$WHO"
        make_data_folder "$WHO"
        make_tracks_folder
        put_program "$2" "/opt/$WHO/opentmf-server"
        write_settings "${3:-}"
        write_unit
        systemctl enable --now "$UNIT"
        print_ports "$(port)" udp
        print_page
        echo
        # Data of an earlier installation.
        if as "$WHO" grep -qs '"role": *"owner"' "/var/lib/$WHO/people.json"; then
            echo "This server has an owner already. For a one-time code: $CALL code"
        else
            print_code first
        fi
        check_server
        ;;
    update)
        need_root
        check_program "${2:-}"
        need_server
        put_program "$2" "/opt/$WHO/opentmf-server"
        write_unit
        systemctl restart "$UNIT"
        echo "Updated. Tracks and settings are unchanged."
        check_server
        ;;
    back)
        need_root
        need_server
        go_back "/opt/$WHO/opentmf-server" "$UNIT"
        check_server
        ;;
    check)
        need_root
        need_server
        check_server
        ;;
    code)
        need_root
        print_code
        ;;
    add-tracks)
        need_root
        need_server
        shift
        [ $# -gt 0 ] || fail "name the track files (*.Challenge.Gbx, *.otm3d)"
        for f in "$@"; do
            [ -f "$f" ] || fail "$f does not exist"
            name=$(basename "$f")
            if as "$WHO" test -e "/var/lib/$WHO/tracks/$name"; then
                echo "already there: $name"
            else
                new_file "/var/lib/$WHO/tracks/$name" < "$f"
                echo "copied: $name"
            fi
        done
        if systemctl is-active --quiet "$UNIT"; then
            tell read-tracks
        fi
        ;;
    status | tracks | read-tracks | next | restart | end | transfer)
        need_root
        need_server
        tell "$@"
        ;;
    off)
        need_root
        need_server
        systemctl disable --now "$UNIT"
        ;;
    on)
        need_root
        need_server
        systemctl enable --now "$UNIT"
        ;;
    uninstall)
        need_root
        was=$(port)
        drop_service "$UNIT" "$WHO" "${2:-}" opentmf-server
        echo "Close UDP port $was in both firewalls."
        ;;
    list-install)
        need_root
        need_systemd
        check_program "${2:-}"
        ! installed opentmf-list || fail "it is already installed; use: sudo ./install.sh list-update <opentmf-list>"
        [ -z "${3:-}" ] || is_address "$3" || fail "'$3' is no IP address"
        need_free 23610 udp tcp
        make_user opentmf-list
        make_data_folder opentmf-list
        put_program "$2" /opt/opentmf-list/opentmf-list
        write_list_unit "${3:-}"
        systemctl enable --now opentmf-list
        print_ports 23610 udp tcp
        key=''
        for _ in $(seq 1 20); do
            sleep 0.5
            key=$(as opentmf-list /opt/opentmf-list/opentmf-list --key /var/lib/opentmf-list 2>/dev/null) && break
        done
        [ -n "$key" ] || fail "the list did not start; see: $LOG -u opentmf-list -n 30"
        echo
        echo "The list, for games and for servers elsewhere:  <name or address of this machine>#$key"
        [ -z "${3:-}" ] || echo "For a server on this machine:                   127.0.0.1#$key"
        check_list
        ;;
    list-update)
        need_root
        check_program "${2:-}"
        installed opentmf-list || fail "it is not installed yet; use: sudo ./install.sh list-install <opentmf-list>"
        here=$(sed -n 's/^ExecStart=.* --here //p' /etc/systemd/system/opentmf-list.service)
        put_program "$2" /opt/opentmf-list/opentmf-list
        write_list_unit "$here"
        systemctl restart opentmf-list
        echo "Updated. The key is unchanged."
        check_list
        ;;
    list-back)
        need_root
        installed opentmf-list || fail "it is not installed"
        go_back /opt/opentmf-list/opentmf-list opentmf-list
        check_list
        ;;
    list-check)
        need_root
        installed opentmf-list || fail "it is not installed"
        check_list
        ;;
    list-key)
        need_root
        as opentmf-list /opt/opentmf-list/opentmf-list --key /var/lib/opentmf-list
        ;;
    list-uninstall)
        need_root
        drop_service opentmf-list opentmf-list "${2:-}" opentmf-list
        echo "Close port 23610, UDP and TCP, in both firewalls."
        ;;
    *)
        sed -n '2,30p' "$0" | sed 's/^# \{0,1\}//'
        exit 1
        ;;
esac
