# 54. Peer activity is saved in batches

Status: Accepted
Nicotine+: No counterpart: Nicotine+ keeps no history of the peers it sees

## Context

Peer activity was flushed to `users_seen` every 5 seconds, one transaction per peer, and every peer address was its own transaction too. On a busy server that was 74 transactions a second for about 15,000 distinct peers per 15 minutes. The names are spread over the whole primary key, so nearly every row dirtied its own 16 KiB page, and InnoDB wrote each page twice: 640 GB a day for a 178 MB table.

## Decision

`StatsSink` collects activity and peer addresses in memory, one entry per peer with the times it was first and last seen, and writes them every 15 minutes. A flush sorts the peers by name, so rows on the same page are written together, and sends 1,000 rows per statement, each its own transaction.

Whoever needs the current rows flushes first: the peer statistics endpoint and an IP ban by user name. Forgiving a peer also drops its unsaved searches, which would otherwise return to the counter it just reset. One flush runs at a time, so a reader that flushes also waits for the batch already being written.

SIGTERM flushes and exits, so a restart or a deploy loses nothing.

## Consequences

A crash, a kill or a failed database write loses up to 15 minutes of peer activity: counters, last seen times and addresses. The search scrape sweep judges at least a week of searches, so acting on counters up to 15 minutes old does not change it.

A peer whose address the server reports now counts as seen, because the server reports one only for a peer that is online.
