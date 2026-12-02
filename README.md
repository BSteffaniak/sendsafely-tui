# ssafe

End-to-end encrypted [SendSafely](https://www.sendsafely.com) transfers from
your terminal: a polished full-screen TUI and a scriptable CLI, built on the
[sendsafely-rs](../sendsafely-rs) SDK and the [bmux](https://github.com/BSteffaniak/bmux)
TUI kit.

- **Beautiful TUI**: Inbox / Sent / Workspaces / Archive / Transfers tabs, a docked detail panel with decrypted messages, gradient-accented themes (`vault`, `midnight`, `aurora`, `paper`), a command palette, toasts, and live transfer cards with throughput sparklines.
- **Compose wizard**: pick files with fish-style path completion, or drag and drop them (folders are zipped). Add recipient chips, write a message, set the lifetime, and send. The link appears with one-key copy.
- **Paste a link anywhere** to open that package.
- **Browser sign-in**: `ssafe login` (or the TUI's first screen) opens SendSafely's OAuth page. Tokens refresh themselves and rotate safely. API key and password sign-in remain available.
- **Trusted device**: on first sign-in this machine registers an RSA key, so packages sent to you (or by you) can be opened without the link. SendSafely does not yet accept device keys over OAuth. ssafe tries anyway, and if the server refuses, it offers a one-time unlock: your password (+ SMS code) mints an API key that is stored alongside the OAuth tokens. Or run `ssafe login --add-api-key` later.
- **Secrets stay secret**: API credentials and the device key live in the OS keychain or an sshenv vault, never in the config file.
- **Scriptable**: `ssafe send`, `get`, `pop`, `ls --json`, and more. Decoration goes to stderr and links/JSON go to stdout.

## Install

```sh
cargo install --path packages/ssafe
```

## Usage

```sh
ssafe login                         # sign in with your browser (OAuth, SSO-friendly)
ssafe login --no-browser            # over SSH: open the URL anywhere, paste the redirect back
ssafe login --method api-key        # or: --method password (email + password + SMS code)
ssafe                               # open the TUI (first run shows the same sign-in)

ssafe send report.pdf ./designs -t cfo@example.com -m "Q3 numbers" --life 7
ssafe send notes.txt                # no recipient → yourself (self-drop)
ssafe pop                           # on another machine: download + archive the newest
ssafe ls sent --json | jq '.[0].packageId'
ssafe get @1 -o ~/Downloads         # @N, an ID prefix, or a secure link
ssafe read 'https://acme.sendsafely.com/receive/?…#keyCode=…'
ssafe link @1                       # recover a sent package's link via this device
ssafe device status
ssafe profile list
```

### TUI keys

| Key | Action |
|---|---|
| `1`–`5`, `tab` | switch tabs |
| `↑↓` / `jk`, `g` `G` | move |
| `⏎` / `→` | open details (narrow terminals) |
| `n` | new secure package |
| `d` | download the selected package |
| `y` | copy its secure link |
| `o` | open a link (or just paste one) |
| `a` | archive |
| `/` | filter |
| `ctrl-k` | command palette |
| `t` | cycle theme |
| `?` | help |

## Configuration

`~/.config/sendsafely/config.toml` (override with `SENDSAFELY_CONFIG` or
`SENDSAFELY_CONFIG_DIR`):

```toml
default-profile = "work"
theme = "aurora"

[profiles.work]
host = "https://acme.sendsafely.com"
secret-store = "keychain"   # or "vault"
default-life = 7
download-dir = "~/Downloads/sendsafely"
upload-path = "s3"          # or "proxy" behind restrictive firewalls
```

## Development

```sh
direnv allow   # or: nix develop
cargo nextest run --no-fail-fast
cargo test -p sendsafely_tui_app preview -- --ignored --nocapture   # print rendered frames
```

## License

[MPL-2.0](LICENSE)
