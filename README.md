![AI SLOP](resources/slop-warning-88x31.png)

# Newkitine

Vibecoded replacement for running a lighter nicotine-plus on a server, with a webui.

The Soulseek client underneath is [libsoulseek](https://github.com/PixelMelt/libsoulseek).

Very simple, probably unstable.

Works good enough for me.

## Lidarr

Lidarr can search and download through newkitine. Use the address Lidarr reaches the web interface at, and anything as the API key.

- Indexer, Newznab: URL `http://newkitine:8080`, API path `/api/lidarr`, categories Audio. Turn RSS off.
- Download client, SABnzbd: host and port as above, URL base `/api/sabnzbd`, category `music`.
- Give the download client priority 50 and select it on the indexer. Lidarr shares NZBs from other indexers among the clients with the best priority, and newkitine cannot download those.
- Lidarr must see `<download_dir>/lidarr`. If it is mounted at another path, add a Remote Path Mapping.

![Line count](resources/loc.svg)

![alt text](resources/image.png)
