use std::fmt::Write;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use quick_xml::escape::escape;
use serde::Deserialize;

use crate::api;
use crate::search;
use crate::state::App;

use super::release::{self, MAX_OFFERS_PER_SEARCH, Offer, Wanted};

const PUBLISHED: &str = "Thu, 01 Jan 2026 00:00:00 +0000";
const CAPS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<caps>
<server title="Newkitine"/>
<limits max="100" default="100"/>
<searching>
<search available="no" supportedParams="q"/>
<audio-search available="yes" supportedParams="q,artist,album,year" searchEngine="raw"/>
</searching>
<categories>
<category id="3000" name="Audio"><subcat id="3010" name="MP3"/><subcat id="3040" name="Lossless"/></category>
</categories>
</caps>"#;

const _: () = assert!(MAX_OFFERS_PER_SEARCH < 100);

pub(super) fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/api/lidarr", get(newznab))
        .route("/api/lidarr/nzb/{id}", get(nzb))
}

#[derive(Deserialize)]
struct NewznabQuery {
    t: String,
    #[serde(default)]
    artist: String,
    #[serde(default)]
    album: String,
    year: Option<String>,
}

async fn newznab(State(app): State<Arc<App>>, Query(query): Query<NewznabQuery>) -> Response {
    match query.t.as_str() {
        "caps" => xml(CAPS.into()),
        "music" => {
            if api::require_login(&app).is_err() {
                return failure(900, "Newkitine is not connected to Soulseek");
            }
            let wanted = Wanted {
                artist: query.artist,
                album: query.album,
                year: query.year,
            };
            if wanted.artist.is_empty() && wanted.album.is_empty() {
                return xml(feed(&[probe()]));
            }
            let offers = find(&app, wanted).await;
            app.lidarr.remember(&offers);
            xml(feed(&offers))
        }
        function => failure(202, &format!("No such function ({function})")),
    }
}

async fn find(app: &Arc<App>, wanted: Wanted) -> Vec<Offer> {
    let turn = app.lidarr.searching.clone().lock_owned().await;
    let app = app.clone();
    let responses = tokio::spawn(async move {
        let _turn = turn;
        let query = wanted.query();
        let responses = search::collect(&app, &query).await;
        let peers = responses.len();
        let offers = release::offers(&wanted, responses);
        tracing::info!(query, peers, offers = offers.len(), "searched for lidarr");
        offers
    });
    responses.await.expect("lidarr search panicked")
}

async fn nzb(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let Some(offer) = app.lidarr.offer(&id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        [(header::CONTENT_TYPE, "application/x-nzb")],
        nzb_document(&offer),
    )
        .into_response()
}

fn probe() -> Offer {
    Offer {
        id: "probe".into(),
        title: "Newkitine - Soulseek answers searches only [FLAC]".into(),
        username: String::new(),
        root: String::new(),
        files: Vec::new(),
        size: 1,
        lossless: true,
    }
}

fn xml(document: String) -> Response {
    ([(header::CONTENT_TYPE, "application/xml")], document).into_response()
}

fn failure(code: u32, description: &str) -> Response {
    xml(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><error code="{code}" description="{}"/>"#,
        escape(description)
    ))
}

fn feed(offers: &[Offer]) -> String {
    let mut feed = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/">
<channel>
<title>Newkitine</title>
<newznab:response offset="0" total="{}"/>
"#,
        offers.len()
    );
    for offer in offers {
        let (id, size) = (&offer.id, offer.size);
        let category = if offer.lossless { 3040 } else { 3010 };
        writeln!(
            feed,
            r#"<item><title>{}</title><guid isPermaLink="false">newkitine-{id}</guid><pubDate>{PUBLISHED}</pubDate><category>{category}</category><enclosure url="lidarr/nzb/{id}" length="{size}" type="application/x-nzb"/><newznab:attr name="category" value="{category}"/><newznab:attr name="size" value="{size}"/></item>"#,
            escape(&offer.title)
        )
        .unwrap();
    }
    feed.push_str("</channel>\n</rss>");
    feed
}

fn nzb_document(offer: &Offer) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
<file poster="newkitine" date="0" subject="{}"><groups><group>soulseek</group></groups><segments><segment bytes="{}" number="1">{}</segment></segments></file>
</nzb>"#,
        escape(&offer.title),
        offer.size,
        offer.id
    )
}

#[cfg(test)]
pub(super) mod tests {
    use quick_xml::events::Event;

    use super::*;

    pub fn offer() -> Offer {
        Offer {
            id: "0123abcd".into(),
            title: "Guns N' Roses - \"Live\" & <Loud> [FLAC]".into(),
            size: 300,
            ..probe()
        }
    }

    pub fn document(offer: &Offer) -> String {
        nzb_document(offer)
    }

    #[test]
    fn a_feed_is_well_formed_and_links_each_offer() {
        let feed = feed(&[offer()]);
        let mut reader = quick_xml::Reader::from_str(&feed);
        let mut elements = 0;
        loop {
            match reader.read_event().unwrap() {
                Event::Eof => break,
                Event::Start(_) | Event::Empty(_) => elements += 1,
                _ => {}
            }
        }
        assert_eq!(elements, 12);
        assert!(feed.contains(r#"url="lidarr/nzb/0123abcd""#));
        assert!(feed.contains(r#"<newznab:attr name="size" value="300"/>"#));
        assert!(feed.contains("&quot;Live&quot; &amp; &lt;Loud&gt;"));
    }
}
