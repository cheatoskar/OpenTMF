# Running an OpenTMF server

There is no central server and no account. Whoever wants to play with friends runs a server, at home or on a rented
computer. Players need OpenTMF and the invitation. A server is private until its owner puts it in the
[public list](#the-public-list).

## At home, from the launcher

1. Open **Servers** and load a template, for example *Kart Cup* or *Time Attack*. Every add-on has its own switch and
   settings, in any combination.
2. Click a cup, or put tracks together yourself. An order you like can be saved as a cup of your own.
3. Press **Start server**, then **Copy invitation** and send it to your friends.

Friends in the same network can join at once. For friends elsewhere, the launcher says whether they can get in and opens
the port when you click it (UPnP or NAT-PMP). Where the router does not allow that, open **UDP port 23600** in it by hand
and point it to your computer. The server ends when you close the launcher.

While the server runs, a click under *Play a cup* sends all tracks of a cup and plays them in order.

The game can open a server too: *Party Play > On a local network > Create*. That one ends with your game.

Players choose what to play in the server's waiting room. Under *Servers* you set the frame: which modes and session
types are allowed, and whether you choose the game, everybody votes, or the tracks simply go round.

## On a rented Linux server

Works on x86_64 and ARM64, which includes Oracle's free ARM machines. You need the program `opentmf-server` for that
processor and `scripts/server/install.sh`. The script downloads nothing; read it before you run it.

```sh
sudo bash install.sh install ./opentmf-server            # or with your settings: ... ./opentmf-server server.toml
```

It creates a system user without a login, puts the program in `/opt/opentmf` and the data in `/var/lib/opentmf`, starts a
locked-down systemd service, and prints a one-time code and the port to open.

To build the program yourself on the server (Rust and a C compiler are needed):

```sh
cargo build --release -p opentmf-server
```

`scripts/server/build.sh` builds it on any other computer instead, without a C compiler.

### Open the port twice

Players need **UDP 23600**, in both places. Forgetting one of them is the usual reason why nobody can join.

1. The provider's firewall on its website. Oracle: *Networking > Virtual cloud networks > your network > Security Lists >
   Add Ingress Rules*, source `0.0.0.0/0`, protocol UDP, destination port 23600.
2. The firewall on the machine itself. The script prints the command for the one it finds.

### From the launcher

Open **Servers > Manage another server**, enter the server's address and the one-time code. That makes you its owner; the
code is needed only this first time, because the server then knows your key. It uses the same UDP port as the game, and
the connection is encrypted.

### Management page

The page listens on the server's own address `127.0.0.1` only. Do not open its port. The scripts beside `install.sh` bring
it to **your** computer through ssh and open it in your browser. Leave their window open:

```sh
panel <user>@<address of the server>          # Windows
./panel.sh <user>@<address of the server>     # Linux, macOS
```

Log in with the one-time code. A code works once. With `code` behind the address the script prints a new one first; on the
server itself that is `sudo bash install.sh code`. Without the script:
`ssh -N -L 23680:127.0.0.1:23680 <user>@<address of the server>`, then <http://127.0.0.1:23680>.

| Page | What it does |
|---|---|
| Overview | track, players, load, last events; next track, race again, end the race, remove a player |
| Tracks | send, sort and delete tracks, with their pictures; *Read the folder again* for tracks you copied there yourself |
| Game | session, add-ons with their settings, points, laps and time limit |
| People | roles, friends, bans; hand name and rights of a lost key over to a new one |
| Settings | name, comment, password, number of players, who chooses, what is allowed, the public list |
| Log | what the server wrote since it started |

It is made for phones too, if yours has an ssh app that can forward a port.

Codes never stand in the log. The server puts them into `/run/opentmf/one-time-code`, readable only for itself and root,
and deletes the file when the code is used or after 10 minutes.

### Without a tunnel

Only if you really need it: the page can be reached from outside, but then only over TLS. Put a certificate and its key
where the service can read them, and change `/var/lib/opentmf/server.toml`:

```toml
[web]
enabled = true
address = "0.0.0.0"
port = 23680
certificate = "web-cert.pem"
key = "web-key.pem"
```

A certificate of your own makes the browser warn you; compare the fingerprint before you go on:

```sh
sudo -u opentmf openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 825 \
  -subj "/CN=opentmf" -keyout /var/lib/opentmf/web-key.pem -out /var/lib/opentmf/web-cert.pem
sudo openssl x509 -in /var/lib/opentmf/web-cert.pem -noout -fingerprint -sha256
sudo systemctl restart opentmf-server
```

Then open TCP port 23680 in both firewalls. Without the two files the server refuses to start with such an address.

### Everyday commands

| What | Command |
|---|---|
| Is it running? | `systemctl status opentmf-server` |
| Log | `sudo journalctl --namespace=opentmf -u opentmf-server -f` |
| Restart the program | `sudo systemctl restart opentmf-server` |
| Track, players, load | `sudo bash install.sh status` |
| List the tracks | `sudo bash install.sh tracks` |
| Take over tracks you copied into the folder | `sudo bash install.sh read-tracks` |
| Next track / race again / end the race | `sudo bash install.sh next` / `restart` / `end` |
| A player lost the key | `sudo bash install.sh transfer <old key> <new key>` |
| New version | `sudo bash install.sh update ./opentmf-server` |
| Stop it until further notice / start it | `sudo bash install.sh off` / `on` |
| A second server with its own port | `sudo bash install.sh --name football install ./opentmf-server football.toml`, later `--name football` before every command |
| Remove (tracks and settings stay) | `sudo bash install.sh uninstall` |

## As a container

From the top folder of the source code:

```sh
podman build -f scripts/server/Containerfile -t opentmf-server .
podman run -d --name opentmf --network host -v opentmf-data:/data \
  --read-only --cap-drop all --security-opt no-new-privileges --memory 512m opentmf-server
podman exec opentmf cat /data/one-time-code
```

The last line prints the one-time code of the first start. For a new one: `podman kill -s USR1 opentmf`, then the same
line again. The file goes when the code is used, after its time, or when the server ends; the log never shows a code. `docker` takes the same options. `--network host` lets the page stay on the
server's own `127.0.0.1`; ports and tunnel are the same as above. The everyday commands work here too:
`podman exec opentmf opentmf-server --tell /data status`.

## The public list

*Play Online* in the game shows favourites, games in your network and, if a list is set, the servers in it. A server is
only listed when its owner switches it on: `public = true` in `server.toml`, or *Show publicly* when you create a game
under *Play Online*. It is off by default.

**Everybody can then see your internet address**, the name of the server, the track, the kind of game and the number of
players. Whoever opens your server in the game also sees its comment, its limit and all its tracks. Names of players are
only shown there to computers of your own network; `player_names` in `server.toml` or the page *Settings* changes that to
everybody or nobody. The UDP port has to be open: the list asks the server from outside, and one that
does not answer is not shown. The server's status says how it stands: `checking`, `listed`, `unreachable`, `refused` or
`silent` (the list does not answer). Without the list everything else works as before.

A list is written as `name#key`. A program can have one built in (`OPENTMF_LIST` while building). Another one is set for a
server in `server.toml` (`list = "..."`) and for the game in `settings.toml` (`server_list = "..."` under `[network]`; an
empty text switches the list off).

A server that nobody looks after should not wait for anybody either: `choice = "rotation"` with `start_after_seconds` and
`start_min_players` starts by itself once enough players are there, and `longest_race_minutes` ends a race that nobody
finishes. `idle_minutes` makes spectators of players who touch nothing for so long. `scripts/server/kart-cup.toml` is an
example.

### Running a list

[PUBLIC-SERVER.md](PUBLIC-SERVER.md) leads through it step by step, with a locked-down service for the list and a server
beside it. `opentmf-list` is a small program of its own and needs one port for UDP and TCP, by default 23610:

```sh
cargo build --release -p opentmf-list
./opentmf-list /path/to/folder
./opentmf-list --key /path/to/folder
```

The last line prints the key for `name#key`. `list.key` in the folder is made on the first start. Keep a copy: games
recognise the list by it, and with a new one all of them have to be changed. `blocked.txt` in the same folder keeps
servers out, one key or IP address per line; changes count within ten seconds. A server on the same machine reports to
`127.0.0.1`; for that the list has to know its public address (`--here <address>`).

The program stores nothing else. Servers are only kept in memory and forgotten three minutes after their last report. The
log has no addresses, only the number of servers once an hour. At most 1000 servers are listed, four from one address.

## Good to know

- **Times.** A server without the game's files compares finish times with its own clock. To drive every finish again and
  refuse wrong times it needs a build with the feature `fv` and the `Packs` folder of a game you own (`packs` in
  `server.toml`). Everything else works without.
- **Walls.** Projectiles bounce off the walls of 3D tracks on every server. On tracks of the game that takes the same build
  and `packs`; otherwise they fly straight on and the shooter's program says where a wall ends them.
- **Room for tracks.** At most 500 tracks of up to 32 MB each. Those you send may take 2 GB together; more can be copied into
  the folder.
- **Tracks.** Only put tracks on a server that you may pass on.
- **Chat and votes.** Players can write to each other and vote on the next track. `chat = false` and `ballots = false` in
  `server.toml` switch them off, as do the server settings in the race menu. What is written goes to the players and is
  not kept: no log, no status. Players with a program from before there was a chat play along without it. A vote passes
  with more yes than no, at least two yes and a third of the players voting; then there is a minute without votes.
- **Panels during a race.** A server can show small panels at the edge of the players' screens: a live ranking, the records
  of the track, this track and the next one, a button to vote, a greeting, and your own from `panels.json`. All are off at
  first (`[panels]` in `server.toml`, *Settings* on the management page); every player can hide them with the P key. The
  format, the limits and the way for a program of yours to fill them are in [SERVER-PANELS.md](SERVER-PANELS.md).
- **One address only.** `address` in `server.toml` makes the server listen on that IP address alone; `"127.0.0.1"` is good for
  a try on one computer.
- **Bans.** A ban holds for the player's key. Because a new key is quickly made, the server also turns away unknown keys from
  the same internet address for an hour; whoever has played there before still gets in. Lifting the ban ends both.
- **Passwords.** Do not use one that you also use elsewhere. Neither the launcher nor the game puts it on a command line.
- **Your key.** The server knows you by a key on your computer, not by a password. The game shows it as 24 words before
  the first game over the network, and again under *Play Online > My key*. Write them down: typed in there on another
  computer, they bring the same key back. A file with a passphrase works too: *Servers > Join > Your key* in the launcher.
  Without either, an owner or admin can hand a player's name and rights over to a new key; a lost owner key takes somebody
  with access to the server's machine (a new one-time code).
- **The server's key** is `server.key` beside `server.toml`. Keep it when you move the server; with a new one every player
  gets a warning that this is not the server they know.
