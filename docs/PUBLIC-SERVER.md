# Public servers with their own list

How to put servers on the internet that run by themselves, day and night, and show up in *Play Online* for everybody who uses
your list. There are three examples, and each works without the others:

- `kart-cup.toml`: a kart cup on tracks of the game. It starts with one player, plays cups of four races and goes on with
  the next tracks.
- `football.toml`: car football in the arenas of OpenTMF, matches of five minutes, ten players and six who watch.
- `portal-coop.toml`: the tracks of the campaign *Portals Co-op*, for two to four players who solve them together.

[SERVER.md](SERVER.md) explains the server itself.

You need a rented Linux machine with systemd (ARM64 or x86_64), ssh access with `sudo`, and about 20 minutes. Other
services on that machine are left alone: the list and each server get their own user, folder and limits, and a log of their
own. All of them together get at most one processor core, 1 GB of memory and 512 processes, and when time is short the other
services come first (`/etc/systemd/system/opentmf.slice`). In this guide `203.0.113.7` stands for the public address of the
machine and `list.example.org` for a name that points to it.

## 1. Build the programs

On your own computer with Rust, in the source code (Windows: in the Git Bash). ARM64 is the default; add `x86_64` behind the
folder for the other kind:

```sh
bash scripts/server/build.sh /path/to/package
```

The folder then holds `opentmf-server`, `opentmf-list`, `install.sh`, the settings, the folders `arenas` and `portal-coop`, this guide and
`SHA256SUMS`.

## 2. Look at the machine, then open the ports

Before anything else, note how the machine is now (`ssh <user>@203.0.113.7`):

```sh
sudo iptables-save > firewall-before.txt    # every rule of the firewall (IPv4); keep this file
free -h                                     # memory: at least 1 GB should be available
df -h                                       # disk: at least 2 GB free
nproc                                       # processor cores
```

If something else already runs there, also note how you can tell that it answers: its page opens, its players can join. Look
again **after every step of this guide**. If it no longer answers, take that step back before you go on (the last section says
how) and look for the reason first.

| Port | Protocol | For |
|---|---|---|
| 23600 | UDP | the kart cup |
| 23601 | UDP | football |
| 23602 | UDP | portals co-op |
| 23610 | UDP and TCP | the list |

Each is needed in two places: in the firewall on the provider's website and in the one of the machine. `install.sh` prints
the commands for the second in steps 4, 5 and 7; it changes no firewall itself. Open nothing else.

**Before `sudo netfilter-persistent save`** (Oracle's Ubuntu images) compare what is in force with what was there before:

```sh
sudo iptables-save | diff firewall-before.txt -
```

The command stores **all** rules in force at that moment, not only the new ones. Others that containers or a block list have
set only for a while would come back after every restart, twice or out of date. Save only when nothing but the new ports is
different (dates and the counters in brackets change all the time) and `firewall-before.txt` holds no such rules either.
Otherwise leave it: the ports are open until the next restart, and you can find out first where the other rules come from.

## 3. Copy everything over

```sh
scp -r /path/to/package <user>@203.0.113.7:opentmf
ssh <user>@203.0.113.7
cp firewall-before.txt opentmf/       # so that the commands of this guide find it
cd opentmf && sha256sum -c SHA256SUMS
```

## 4. Start the list

```sh
sudo bash install.sh list-install ./opentmf-list 203.0.113.7
```

The address at the end is the one players reach the machine at. The list needs it, because a server on the same machine
reports from inside. The script prints two lines:

- `127.0.0.1#KEY` for the servers on this machine, needed in steps 5 and 7,
- `<name>#KEY` for the games.

**Keep a copy of `/var/lib/opentmf-list/list.key` somewhere safe** (`sudo cat` it). Games know the list by this key; with a
new one all of them would have to be changed.

`list-install`, and `install` and `update` below, end with a check: the program runs on this processor, the service is running
and starts with the machine, and somebody listens on the port. Every line has to say `ok`. `sudo bash install.sh list-check`
and `sudo bash install.sh check` repeat it at any time. If the program does not run, compare `sha256sum -c SHA256SUMS`, then
remove it as described at the end; nothing else on the machine has changed.

## 5. Start the kart cup

Write the first of the two lines into `kart-cup.toml`, change the name of the server if you like, then install it:

```sh
nano kart-cup.toml          # list = "127.0.0.1#KEY"
sudo bash install.sh install ./opentmf-server kart-cup.toml
```

It prints a one-time code. Enter it in the launcher under **Servers > Manage another server** together with the machine's
address: that makes you the owner. Whoever enters it first is the owner, so do it now. The launcher has to be at least as new
as the server; an older one does not know all settings.

## 6. Add the tracks

`share_tracks = false` means that the server passes no track on. Every player drives the file of their own installation, and
the server needs the same files for their names and checksums. On your computer they are in the folder of the game under
`GameData/Tracks/Campaigns/Nations`. Copy the ones you want to the machine, then:

```sh
sudo bash install.sh add-tracks tracks/*.Challenge.Gbx
sudo bash install.sh tracks
```

The files stay in a folder only the server can read. Do not put them into a public place.

## 7. Start football

The same for the second server. Its name comes before the command, here and later:

```sh
nano football.toml          # list = "127.0.0.1#KEY"
sudo bash install.sh --name football install ./opentmf-server football.toml
sudo bash install.sh --name football add-tracks arenas/*
```

Portals co-op goes the same way, with `--name portal-coop`, `portal-coop.toml` and `add-tracks portal-coop/*`.

It has an owner of its own, so this one-time code has to be entered too. The arenas belong to OpenTMF, and every game of version
0.5 has them; should a later version change them, this server passes its own on (`share_tracks = true`). Therefore put no
other tracks into its folder. Further servers work in the same way: another name, and another port in the settings.

## 8. See whether it works

```sh
sudo bash install.sh status
sudo bash install.sh --name football status
```

`listed` behind the public list means that the list has reached the server from outside its port. `unreachable`: UDP 23600
is closed on the machine. The list asks a server beside it from inside, so it does **not** notice when the provider's
firewall is still closed; that only shows when somebody joins from elsewhere.

To see the list in a game that has no list built in, put this into its `settings.toml` and start it again:

```toml
[network]
server_list = "list.example.org#KEY"
```

Then *Play Online* shows the servers. Join with two computers in different networks: the kart cup begins
15 seconds after the first one has come, and the second one drives from its next race on.

What players notice in the kart cup:

- Who comes during a cup drives from its next race on, with no points for the races before, and is in the next cup from the
  start.
- Who lacks a track, or has another version of it, sees that in the waiting room and sits out this race. The next track is
  another chance.
- A race ends at the latest after `longest_race_minutes`, so nobody holds up the others by leaving the computer.

- Who drives for `idle_minutes` without touching anything only watches from then on, and nobody waits any more. The next key
  or button brings them back: into the race that is on if their car is still in it, otherwise into the next one.

And in football:

- Whoever is alone practises. As soon as a second player has loaded the arena, a match begins.
- The server draws the teams for every match, 1 against 1 up to 5 against 5. Whoever comes during a match watches until it is
  over, and so does the odd one out; who has waited longest is in first.
- From eight players on the next match is on the large arena.
- A draw goes on until the next goal, but at the latest after `longest_race_minutes` the match ends without a winner.
- `idle_minutes` works here too: who touches nothing goes to the spectators, and is in again from the next match on after the
  next key or button.
- Who has not loaded a track 20 seconds after two others have watches that race and is in the next one.

And in portals co-op:

- Whoever is alone waits. A race begins 20 seconds after the second player has come; whoever comes later watches it and drives
  from the next one on.
- The race is over when everybody has finished. Whoever leaves is no longer waited for, and once only one car is left all doors
  that need several are open for it.
- `longest_race_minutes` does not end such a race. If nobody gets on, the players vote for the next track.
- `idle_minutes` makes a spectator of whoever touches nothing.

## Optional: keep the ports out of the connection table

Linux remembers every "connection" for its firewall in one table for the whole machine, and for UDP also every single packet
from a new address, for about half a minute. A flood of packets with made-up addresses can fill that table, and then the
other services on the machine have trouble with new connections. The servers do not need the table: their ports are simply
open. These commands leave them out of it. They are for machines whose firewall is `iptables` (Oracle's Ubuntu images); with
`ufw` or `firewalld` leave this step out.

They go for IPv4 only. Whoever has given the machine an IPv6 address too needs the same ones with `ip6tables`.

Look first at what is there, and keep it:

```sh
sudo iptables-save > firewall-before-notrack.txt
sudo iptables -L INPUT -n --line-numbers | grep 236        # the ports of step 2 have to be open by ACCEPT rules
```

Then:

```sh
for port in 23600 23601 23602 23610; do
  sudo iptables -t raw -I PREROUTING -p udp --dport $port -j NOTRACK
  sudo iptables -t raw -I OUTPUT -p udp --sport $port -j NOTRACK
done
```

Now join once more from outside. If that no longer works, take the way back at once: the same commands with `-D` instead of
`-I`. Up to here a restart of the machine takes the rules away as well. `sudo netfilter-persistent save` keeps them; it saves
**all** rules that are in force at that moment, also those another service has set for a while, so compare
`sudo iptables-save` with `firewall-before-notrack.txt` first. The provider's own firewall is not concerned. Against a flood that
fills the line itself only the provider can help.

## Building the list into the games

A program built with `OPENTMF_LIST` in the environment uses that list unless the player sets another one or an empty text:

```sh
OPENTMF_LIST="list.example.org#KEY" cargo build --release …
```

This goes for the game, the launcher and the server program. Use a name, not the bare address: the name can be pointed to
another machine later, and with the same `list.key` nobody has to change anything. While the list cannot be reached, games
show favourites and the own network as before.

## When the address or the machine changes

`list-install` takes an IP address, no name: the list hands it on to the players as the address of the servers beside it. Games
only know the name and the key. So when the address changes, tell the list, and let the name point to the new one:

```sh
sudo bash install.sh list-uninstall                               # without --all: the key stays
sudo bash install.sh list-install ./opentmf-list 203.0.113.8      # the new address
```

On a new machine follow this guide from the start, but after step 4 put the key you saved in place of the new one, before the
servers get theirs:

```sh
sudo systemctl stop opentmf-list
sudo sh -c 'cat list.key > /var/lib/opentmf-list/list.key'
sudo systemctl start opentmf-list
sudo bash install.sh list-key                                     # the old one again
```

## Another version

Copy the new package into a **new** folder, never over the old one, and check it there:

```sh
scp -r /path/to/package <user>@203.0.113.7:opentmf-new
ssh <user>@203.0.113.7
cd opentmf-new && sha256sum -c SHA256SUMS
sudo bash install.sh list-update ./opentmf-list
sudo bash install.sh update ./opentmf-server
sudo bash install.sh --name football update ./opentmf-server
sudo bash install.sh --name portal-coop update ./opentmf-server
```

One after the other, each with a look at its check. Settings and tracks on the machine stay as they are; the three `.toml` files
of the package are only for the first time. If one of them does not run, `back` (`list-back`) brings the version before.
Delete the old folder when everything has run for a while.

Update the servers together with every release of OpenTMF that changes the network protocol or the physics: only games with the
same two numbers can join, all others are told which side is older. `./opentmf-server --version` shows both, and so does the
log at the start.

## Everyday commands

| | |
|---|---|
| `sudo bash install.sh status` | players, track, standing in the list |
| `sudo journalctl --namespace=opentmf -n 50` | the log of all, without addresses; at most 50 MB are kept. `-u opentmf-football`: only that one |
| `sudo systemctl restart opentmf-server` | the running cup is lost, players come back by themselves |
| `sudo bash install.sh check` | program, service and port |
| `sudo bash install.sh update ./opentmf-server` | another version; settings and tracks stay |
| `sudo bash install.sh back` | the version before the last update again (`list-back` for the list) |
| `sudo bash install.sh list-update ./opentmf-list` | the same for the list |
| `sudo bash install.sh off` / `on` | stops the server until it is switched on again / starts it |

With `--name football` before the command (`install.sh --name football status`) all of these mean the football server; its
service is called `opentmf-football`. After a crash and after a restart of the machine every service starts by itself, and none
of them needs the others: without the list the servers run on, only nobody new finds them.

To keep a server out of the list, write its key or address into `/var/lib/opentmf-list/blocked.txt`, one per line. To make
your own server private again without removing it, set `public = false` in `/var/lib/opentmf/server.toml` and restart it, or
use the launcher.

## The way back

```sh
sudo bash install.sh uninstall --all
sudo bash install.sh --name football uninstall --all
sudo bash install.sh --name portal-coop uninstall --all
sudo bash install.sh list-uninstall --all
```

This removes programs, services, users, tracks, settings, keys and the log. Without `--all` the data stays. Then close
UDP 23600, UDP 23601, UDP 23602 and UDP/TCP 23610 in both firewalls, undo the optional step if you took it (`-D` instead of `-I`), and delete the folder `opentmf` you copied over. Save `list.key` first if
games already have the list built in.
