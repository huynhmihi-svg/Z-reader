# Z-reader

Back up the chat data of the account signed in on this PC.

One Windows exe. No Python, .NET or VC++ runtime.

```
ZReader.exe   4.7 MB   Windows x64   requires administrator
```

## What it does

1. Checks that the app is running and finds the active account.
2. Reads the key from the app process (or `--pass`).
3. Decrypts the account database, builds SQLite and an HTML archive.
4. Packs everything into one zip next to the exe and removes the plaintext.

Nothing leaves the machine.

## Use

1. Open the app, sign in, open a few conversations.
2. Run `ZReader.exe`, accept the UAC prompt.
3. Press **Start backup**.

Result:

```
ZExport_<UID>_<timestamp>.zip
└── <UID>/
    ├── z_all.db
    └── html/index.html
```

A 2 GB account takes about 2 minutes.

## Command line

| Command | Purpose |
|---|---|
| `auto` | run the pipeline in a console |
| `scan` | list data folders and accounts |
| `key` | print the key found in the running app |
| `--pass <hex>` | supply the key |
| `--src <dir>` | process a copied data folder |
| `--all` | process every account found |
| `--keep` `--no-html` `--no-zip` | keep plaintext / skip HTML / skip packing |

## Build

Rust stable + Visual Studio 2022 Build Tools.

```bat
build.bat
```

`build.rs` embeds the icon and the administrator manifest; `.cargo/config.toml` links the CRT statically.

## Documentation

- [Usage](docs/01-huong-dan-su-dung.md)
- [Architecture](docs/02-kien-truc.md)
- [Data format](docs/03-dinh-dang-du-lieu.md)
- [Development](docs/04-phat-trien.md)

## License

MIT
