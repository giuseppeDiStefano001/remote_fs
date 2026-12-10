# remote-fs

Remote File System in Rust

## Struttura

## Ambiente

Ubuntu 24.04 su WSL2, Rust, libfuse3-dev, pkg-config.

## Server

Avvia il server con `cargo run -p rfs-server`. Per impostazione predefinita
ascolta su `127.0.0.1:3000` e usa `./data` come root dei file. Configura
l'indirizzo con `RFS_LISTEN` e la directory con `RFS_ROOT`.

L'API supporta `GET /list/{path}`, `GET` e `PUT /files/{path}`,
`POST /mkdir/{path}` e `DELETE /files/{path}`. `GET /list` elenca la root;
la cancellazione di una cartella richiede che sia vuota.
