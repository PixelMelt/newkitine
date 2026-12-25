# 52. The settings payload names the WebDAV server

Status: Accepted (refines ADR 0049)
Nicotine+: No counterpart

## Context

ADR 0049 sent the browser only whether a WebDAV server is configured. The Preferences page asked for paths "on the WebDAV server" without saying which one, could not tell whether it answers, and offered Fast scan and Rescan on startup under WebDAV although the first is required and the second lists the tree twice.

## Decision

`SettingsPayload.webdav` is the configured base URL, or null. `WebDav::new` already refuses a URL that carries credentials, so the username and password still never leave the server. `POST /api/webdav/test` sends one PROPFIND for the base URL and answers 204, or 502 with the failure.

The Preferences page saves `fast_scan` on and `scan_on_startup` off whenever `share_storage` is `webdav`, and hides both controls. The server rule of ADR 0049 stands: WebDAV shares without `fast_scan` are still refused.

## Consequences

Anyone who can open the web interface can read the WebDAV URL. A WebDAV configuration saved with `scan_on_startup` on keeps it until the next save from the Preferences page.
