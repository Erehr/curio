# Server

`curio-server` keeps libraries on a Linux computer without a desktop, such as a home server or NAS, so they are there while other computers are off. Open them from other devices: in a browser, or in Curio as [network libraries](sharing.md#open-a-library-of-another-computer).

<figure class="curio-shot curio-shot--clear" markdown>
![A painting open in Curio in a tablet's browser, with sidebar, strip and Inspector](../../assets/screenshots/browser-tablet.png)
<figcaption>A library open in a tablet's browser. It looks the same from a server as from a computer.</figcaption>
</figure>

It is the same Curio without the window. It watches locations, makes thumbnails and backups and finishes downloads even while no device is connected. The library files are the same, so a library can move from a computer to the server and back.

What needs a window isn't available on a server. See [What needs a desktop](#what-needs-a-desktop).

## Install with Docker

The image `ghcr.io/erehr/curio-server` is for x64 and arm64 and includes FFmpeg.

1. Make a folder for it and get [`compose.yaml`](https://github.com/Erehr/curio/blob/main/server/compose.yaml):

    ```bash
    mkdir curio && cd curio
    mkdir data libraries
    curl -O https://raw.githubusercontent.com/Erehr/curio/main/server/compose.yaml
    ```

2. In `compose.yaml` set `CURIO_ADDRESS` to the address devices use to reach the computer, `TZ` to the local time zone, and `user` to the user and group that own the folders (`id -u` and `id -g`).
3. Start it: `docker compose up -d`.
4. Make a library, or [bring one](#add-libraries):

    ```bash
    docker exec curio curio-server add-library /libraries/Photos.curio --new
    ```

5. Let a device in: `docker exec -it curio curio-server pair`.

Keep these folders apart, so each can be on the drive that suits it:

| In the container | What it is | Where to keep it |
|---|---|---|
| `/data` | Settings, sign-ins and plugins | Small. Include it in backups |
| `/libraries` | The libraries, with their databases and managed files | A drive of the server itself. The database can be damaged on a network share |
| `/media/…` | Originals that stay where they are, added as [locations](locations.md) | Anywhere, also a network share. Add `:ro` to the line in `compose.yaml` if Curio should never write there |

## Install as a service

1. Unpack `curio-server-<version>-linux-x64.tar.gz` from the [releases](https://github.com/Erehr/curio/releases) and copy the program: `sudo install curio-server /usr/local/bin/`.
2. Install `ffmpeg` with the package manager. Without it, video and sound have no thumbnails and can't be converted for browsers.
3. Add a user for it and start the service:

    ```bash
    sudo useradd --system --home-dir /var/lib/curio curio
    sudo cp curio-server.service /etc/systemd/system/
    sudo systemctl enable --now curio-server
    ```

4. Run the commands below as that user, for example:

    ```bash
    sudo -u curio curio-server add-library /var/lib/curio/Photos.curio --new --data /var/lib/curio
    sudo -u curio curio-server pair --data /var/lib/curio
    ```

The service answers the home network. To put a proxy in front of it instead, remove `--network` from its `ExecStart` line.

## Add libraries

`add-library <folder> --new` makes a library. To move one from a computer:

1. Quit Curio there, so nothing writes to the library any more.
2. Copy the whole `.curio` folder to the server. The user the server runs as has to own it.
3. Run `add-library <folder>`. It opens the library once and says if something is wrong with it.
4. Files that stay outside the library have another path on the server. List the library's locations and point each to its new folder. Tags, ratings and folders stay:

    ```bash
    curio-server call location.list --library Photos
    curio-server call location.relocate '{"id": 3, "path": "/media/photos"}' --library Photos
    ```

Devices may open every library on the server's list. Give a library to one computer at a time: two copies that both change can't be brought together again.

A library whose drive is disconnected closes, and opens again once the drive is back.

## Commands

The commands work while the server runs. With Docker, put `docker exec curio` in front. Without Docker, name the settings folder with `--data`, or once with the variable `CURIO_DATA`.

| Command | What it does |
|---|---|
| `pair` | Shows a link, a QR code and a six-digit code that let one more device in within five minutes |
| `devices`, `remove-device <device>` | Lists the signed-in devices, or signs one out |
| `libraries`, `add-library <folder>`, `remove-library <library>` | Lists, adds and removes libraries. Removing one leaves its files alone |
| `settings <library> [<json>]` | Shows a library's settings, or changes the ones given. The library closes for a moment |
| `backup <library>`, `backups <library>`, `restore <library> <backup>` | Makes, lists and restores [backups](backup.md) of the database. A backup is also made daily when the library has changed |
| `call <operation> [<json>]` | Runs an operation of Curio's [API](../../api/index.md) with every permission. Paths are the server's |
| `status` | Says whether the server answers, and which libraries are open |

For example, this puts backups on another drive and imports what lands in a folder. The folders have to exist, and with Docker they have to be mounted:

```bash
curio-server settings Photos '{"backup_dir": "/backups", "backup_keep": 30}'
curio-server settings Photos '{"auto_import": {"enabled": true, "watches": [{"path": "/inbox", "after": "transfer"}]}}'
```

`watches` replaces all watched folders of the library. Leave it out to keep them, as in `{"auto_import": {"enabled": false}}`. `after` says what becomes of a file once it is imported: `transfer` moves it into the library, `keep` leaves it where it is.

Messages go to the container's or the service's log: `docker logs curio`, or `journalctl -u curio-server`.

## Options

Options of `serve` are set where it is started: as variables in `compose.yaml`, or in the `ExecStart` line of the service. Restart the server after a change. An option that is removed again is back at its default.

| Option | Variable | What it does |
|---|---|---|
| `--data <folder>` | `CURIO_DATA` | Where settings, sign-ins and plugins are. `/data` in the container, `/var/lib/curio` for the service |
| `--network` | `CURIO_NETWORK` | Answers the home network, not only programs on the same computer. On in the container and in the service |
| `--port <port>` | `CURIO_PORT` | `41735` by default. With Docker, change the first number under `ports` instead |
| `--address <address>` | `CURIO_ADDRESS` | Where devices find the server: its own address with Docker, or that of a proxy or VPN |
| `--proxy <address,...>` | `CURIO_PROXY` | Proxies on other computers or in other containers. See [Addresses and encryption](#addresses-and-encryption) |
| `--name <name>` | `CURIO_NAME` | What devices call the server. The computer's name by default |
| `--cache <folder>` | `CURIO_CACHE` | Keeps thumbnails and previews there instead of in each library |
| `--link-previews` | `CURIO_LINK_PREVIEWS` | Fetches preview pictures of saved web links from their sites. Off by default |

## Addresses and encryption

Curio on another computer always connects encrypted. A browser does so only through a proxy or VPN with a certificate. Over plain HTTP anyone on the same network could read what is sent, including the sign-in, so use that at home only. See [Security](sharing.md#security).

Curio answers only home networks, VPNs and the computer itself. A proxy in front of it passes on whatever it lets in, so everyone who can reach the proxy can reach the sign-in page.

- **Tailscale** on the same computer: run `tailscale serve --bg 41735` and set `--address` (`CURIO_ADDRESS`) to the `https://….ts.net` address it prints.
- **Caddy**:

    ```text
    curio.example.org {
      reverse_proxy 127.0.0.1:41735
    }
    ```

- **nginx**:

    ```nginx
    server {
      listen 443 ssl;
      server_name curio.example.org;
      ssl_certificate     /etc/ssl/curio.example.org.pem;
      ssl_certificate_key /etc/ssl/curio.example.org.key;
      client_max_body_size 64m;

      location / {
        proxy_pass http://127.0.0.1:41735;
        proxy_http_version 1.1;
        proxy_buffering off;
        proxy_read_timeout 1h;
        proxy_set_header Host $http_host;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $http_connection;
      }
    }
    ```

Set `--address` to the proxy's address, so links lead there. When the proxy runs on another computer or in another container, also name it with `--proxy` (`CURIO_PROXY`), as an address or a range such as `172.16.0.0/12`. Otherwise Curio takes an encrypted connection for a plain one: sign-ins end after 30 days and plugin pages don't load. Name only proxies there, since Curio believes what they say about a connection.

## Plugins

Copy a plugin's folder into `plugins` in the data folder and restart the server. It is then on in every library, with the permissions it asks for. Its settings are in `plugin-settings`, which can be copied from the computer where they were set.

Plugins stay with the library: their windows, views and Inspector widgets open on [every device](sharing.md#plugins-on-a-device) that opens a library of the server, phones included.

### Programs for plugins

The [Downloader](https://github.com/Erehr/curio-plugins/tree/main/curio-downloader) plugin needs yt-dlp and gallery-dl, which don't come with Curio or its image. Put them in `tools` in the data folder. This is for x64, in the folder of `compose.yaml`:

```bash
mkdir -p data/tools && cd data/tools
curl -L -o yt-dlp https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_linux
curl -L -o gallery-dl https://codeberg.org/mikf/gallery-dl/releases/download/v1.32.23/gallery-dl.bin
curl -L -o deno.zip https://github.com/denoland/deno/releases/latest/download/deno-x86_64-unknown-linux-gnu.zip
unzip deno.zip && rm deno.zip
chmod +x yt-dlp gallery-dl deno
```

- yt-dlp needs [Deno](https://github.com/yt-dlp/yt-dlp/wiki/EJS) for YouTube only.
- Sites change often. When downloads fail, get the newest versions the same way, or run `docker exec curio /data/tools/yt-dlp -U`.
- On arm64 take `yt-dlp_linux_aarch64` and `deno-aarch64-unknown-linux-gnu.zip`. There is no single file of gallery-dl for it.
- Other programs, or gallery-dl on arm64, go into an image of its own. In `compose.yaml` replace the `image` line, then run `docker compose up -d --build`:

    ```yaml
    build:
      dockerfile_inline: |
        FROM ghcr.io/erehr/curio-server:latest
        USER root
        RUN apt-get update && apt-get install -y gallery-dl
        USER curio
    ```

- On a server without Docker, programs installed with its package manager work too. One in `tools` is used first.

## What to back up

The server backs up each library's database daily when it has changed, and keeps 10 backups in the library's folder. These hold tags, folders and notes, [not the files](backup.md#originals-plugins). Back up with a separate tool:

- The data folder (`/data`, or `/var/lib/curio` for the service). Without it, every device has to sign in again.
- The library folders. They hold the imported files, chosen thumbnails and the database backups.
- The folders added as locations.

## Delete files

Devices move assets to the trash but can't delete them for good. On the server, this empties a library's trash:

```bash
curio-server call item.purge '{"all": true}' --library Photos
```

The files then go to a folder named `.Trash-<user id>` on the same drive. Delete what is in it to free the space.

## Update

A newer version upgrades the library's database when it first opens it and keeps a copy of the old one. Afterwards an older Curio may refuse the library, so update the computers and phones that use it too. Open browser pages reload by themselves.

- **Docker**: In the folder of `compose.yaml` get the newest release and start it:

    ```bash
    docker compose pull
    docker compose up -d
    ```

    To stay on a version, name it in `compose.yaml` in place of `latest`, such as `ghcr.io/erehr/curio-server:1.5.0`.
- **Service**: replace the program and run `sudo systemctl restart curio-server`.

Stopping the server saves what is under way. A device that was sending a file goes on with it after the start.

## What needs a desktop

- Thumbnails that only a plugin's page can draw. They wait, and are made once the library is open in Curio on a computer.
- Plugins whose page downloads or reads files with parts of a browser that a server doesn't have. The official ones don't.
- [Auto-Transfer](auto-transfer.md). Set it up in Curio on a computer or phone, with the server's library as its source or destination.
- Changing the settings of plugins and actions. What was set on a computer keeps working.
- Curio's API and MCP for other programs. On the server itself use `call`.

## Related guides

- [Other devices](sharing.md): What a device can do, and how it signs in.
- [Backup](backup.md): What a database backup holds, and what else to back up.
- [Locations](locations.md): Files that stay where they are.
