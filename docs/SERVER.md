# Running an OpenTMF server

There is no central server and no account. Whoever wants to play with friends runs a server, at home or on a rented
computer. Players need OpenTMF and the invitation.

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
sudo bash install.sh install ./opentmf-server
```

It creates a system user without a login, puts the program in `/opt/opentmf` and the data in `/var/lib/opentmf`, starts a
locked-down systemd service, and prints a one-time code and the port to open.

To build the program yourself on the server (Rust and a C compiler are needed):

```sh
cargo build --release -p opentmf-server
```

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

The page listens on the server's own address `127.0.0.1` only. Do not open its port. Run this on **your** computer and
leave it open:

```sh
ssh -N -L 23680:127.0.0.1:23680 <user>@<address of the server>
```

Then open <http://127.0.0.1:23680> and log in with the one-time code. A code works once; for a new one:

```sh
sudo bash install.sh code
```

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
| Log | `journalctl -u opentmf-server -f` |
| Restart | `sudo systemctl restart opentmf-server` |
| New version | `sudo bash install.sh update ./opentmf-server` |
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
server's own `127.0.0.1`; ports and tunnel are the same as above.

## Good to know

- **Times.** A server without the game's files compares finish times with its own clock. To drive every finish again and
  refuse wrong times it needs a build with the feature `fv` and the `Packs` folder of a game you own (`packs` in
  `server.toml`). Everything else works without.
- **Walls.** Projectiles bounce off the walls of 3D tracks on every server. On tracks of the game that takes the same build
  and `packs`; otherwise they fly straight on and the shooter's program says where a wall ends them.
- **Tracks.** Only put tracks on a server that you may pass on.
- **Chat and votes.** Players can write to each other and vote on the next track. `chat = false` and `ballots = false` in
  `server.toml` switch them off, as do the server settings in the race menu. What is written goes to the players and is
  not kept: no log, no status. Players with a program from before there was a chat play along without it.
- **One address only.** `address` in `server.toml` makes the server listen on that IP address alone; `"127.0.0.1"` is good for
  a try on one computer.
- **Passwords.** Do not use one that you also use elsewhere. Neither the launcher nor the game puts it on a command line.
- **Your key.** The server knows you by a key on your computer, not by a password. If you lose it, nobody can make you the
  owner again except somebody with access to the server's machine. Save a backup: *Servers > Join > Your key*.
- **The server's key** is `server.key` beside `server.toml`. Keep it when you move the server; with a new one every player
  gets a warning that this is not the server they know.
