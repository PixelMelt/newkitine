# 53. newkitine is an indexer and download client for Lidarr

Status: Accepted (refines ADR 0040 and ADR 0046)
Nicotine+: No counterpart

## Context

Lidarr finds albums through indexers and fetches them through download clients. [tidarr](https://github.com/cstaelen/tidarr) plugs Tidal into it by posing as both: a Newznab indexer and a SABnzbd download client. Soulseek has no releases, only files in folders of peers who come and go, and a download client must name one folder per release that Lidarr may move files out of and delete.

## Decision

The `lidarr` module speaks both protocols: `GET /api/lidarr` is Newznab and `/api/sabnzbd/api` is the part of SABnzbd that Lidarr calls. Neither checks the API key Lidarr insists on sending: the web interface next to them is unauthenticated, so a key here would protect nothing.

**Search.** A Lidarr search is a normal global search whose responses `search::collect` gathers for a fixed 10 seconds and then cancels. It lives in `SearchState::collections`, not `searches`, so it opens no tab and evicts no search the user made; `search_started` tells the two apart under `list_mutation` as ADR 0051 does for scopes. Lidarr searches run one at a time, which also paces them for the server.

**Offers.** One offer is the files of one format in one folder of one peer, with disc subfolders merged into their album. The folder name, not only a file name, must contain the album. A folder with a gap in its track numbers, or fewer than half the tracks of the most common copy, is dropped, because Lidarr refuses to import an album with missing tracks. The title is the requested artist, the album and year read from the folder name, the quality read from the file attributes, and a tag derived from peer and folder. Using the folder's own name lets Lidarr reject the wrong album. Lidarr blocklists by title and publish date, so the tag and a constant date make a failed offer stay blocked while other peers' copies stay available. The ten most available peers are offered per album and quality, since Lidarr cannot see queues, and always fewer than a full page, so Lidarr never asks for a second one. Offers are kept in memory, bounded, and the NZB carries only the offer id.

**Grabs.** Each grab downloads into `<download_dir>/lidarr/<id>`, because Lidarr deletes the folder after importing and a shared folder could hold the user's own files. The library asks the `DownloadStore` for a destination when a download is enqueued, so `GrabDownloads` wraps the configured store and answers with the grab's folder for files being enqueued by a grab. The mapping is only held for that call; the transfer keeps its destination (ADR 0046). Grabs need local download storage and are refused on WebDAV.

`lidarr_grabs` stores each grab and which files finished. The mark is written in the transaction that finishes the transfer, since automatic clearing removes the row right after. A grab fails when a file is aborted or cleared, when every unfinished file spent 10 minutes failed, or 6 hours passed, without a byte arriving; time without a login does not count. The failed minutes add up across the library's own retries (libsoulseek ADR 0027). The remaining downloads are then aborted and Lidarr looks for another release. These limits are constants (ADR 0018). A finished or failed grab stays until Lidarr removes it, which also discards partial files and deletes its folder.

RSS has nothing to report. A search without artist and album answers with one placeholder item, because Lidarr rejects an indexer whose test returns none.

## Consequences

A search takes 10 seconds, and a queue of them longer than Lidarr's 100 second request timeout makes Lidarr back the indexer off.

A peer's folder can be mislabelled or tagged badly enough that Lidarr cannot match it; the grab is then complete and waits in Lidarr's queue for a manual import.

An offer is forgotten on restart, so grabbing from a stale search page fails and the search has to be repeated.

Transfers a grab started stay in the download list like any other (ADR 0019), also after Lidarr removed the grab. Retrying one then downloads into the removed grab's folder.
