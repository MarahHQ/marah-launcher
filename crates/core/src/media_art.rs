//! Poster art for the Media Library's videos and groups that have no cover, and for the Media
//! Catalog's cards, from free sources that need no key: TVmaze for a series, Wikidata to find
//! the series of an Arabic title, and for a film, Wikidata and Arabic Wikipedia to find it and
//! its English Wikipedia article for its poster. A film's poster there is a non-free picture: the page-image query
//! gives it only when asked for any licence (`pilicense=any`).
//!
//! A lookup runs in the background, one at a time, after each read of the videos folders that
//! changed something ([`wake`]). Its result goes into the card: the poster as its cover, the
//! background when it has none, and the match (a TVmaze id, or no match) as `art_match`, so a
//! card is looked up once. A failure of the network or of a server writes nothing: the card
//! keeps the theme's cover, and the next run tries again. A loose video file is not looked up:
//! its first card moves it into a folder, and the player didn't ask for that.
//!
//! A Media Catalog card is looked up when its source posted no poster with it: as a series when
//! its title marks an episode, else as a film. A title that is only an episode's takes its
//! source's title. What each title found is kept in the core's cache
//! ([`crate::media_cover::TitleArt`]), not in a card, and a title is looked up once: a series'
//! episodes share one lookup, the Media Library's too.
//!
//! The requests go at most one a second, well under TVmaze's limit of 20 in 10 seconds. A
//! "429 Too Many Requests" waits and tries again. A film found at once costs five requests:
//! Wikidata's two searches and their items, the article's picture, and the picture. A year in
//! the title, and Arabic Wikipedia for an Arabic title, cost up to three more. Wikimedia refuses a general
//! User-Agent, so
//! each request names the program, its version and its project page.
// TODO: the player can't fix a wrong match yet. A page for that would clear `art_match` and
// the art it brought.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use launcher_api::HttpRequest;
use serde_json::Value;

use crate::Core;
use crate::media_file::{ArtMatch, Kind};
use crate::media_library::{self, Item, Place, Shelf};
use crate::media_match::{self, Cleaned, WikiPick};
use crate::ports::{Clock, HttpTransport};

/// TVmaze's API.
pub(crate) const TVMAZE: &str = "https://api.tvmaze.com";
/// Wikidata's API.
pub(crate) const WIKIDATA: &str = "https://www.wikidata.org/w/api.php";
/// English Wikipedia's API.
pub(crate) const WIKIPEDIA: &str = "https://en.wikipedia.org/w/api.php";
/// Arabic Wikipedia's API.
pub(crate) const WIKIPEDIA_AR: &str = "https://ar.wikipedia.org/w/api.php";
/// The hosts a request may go to, redirects too.
const HOSTS: [&str; 6] = [
    "api.tvmaze.com",
    "static.tvmaze.com",
    "www.wikidata.org",
    "en.wikipedia.org",
    "ar.wikipedia.org",
    "upload.wikimedia.org",
];
/// The least time between two requests.
const SPACING: Duration = Duration::from_secs(1);
/// How long a 429 waits when the server doesn't say.
const BACK_OFF: Duration = Duration::from_secs(10);
/// The longest wait a 429 may ask for.
const MOST_BACK_OFF: Duration = Duration::from_secs(60);
/// How many times a request goes after a 429.
const MOST_TRIES: u32 = 3;
const MAX_REDIRECTS: u32 = 3;
/// How many Wikidata hits are read.
const MOST_HITS: usize = 7;

/// The User-Agent of every request: the program's name and version, and its project page.
pub(crate) fn user_agent() -> String {
    use launcher_api::brand::{IDS_BINARY, IDS_UPDATE_REPO};
    format!("{IDS_BINARY}/{} (https://github.com/{IDS_UPDATE_REPO})", env!("CARGO_PKG_VERSION"))
}

fn with_params(base: &str, params: &[(&str, &str)]) -> String {
    url::Url::parse_with_params(base, params).map(String::from).unwrap_or_else(|_| base.to_owned())
}

/// TVmaze's search for the show `query`.
pub(crate) fn search_url(query: &str) -> String {
    with_params(&format!("{TVMAZE}/search/shows"), &[("q", query)])
}

/// TVmaze's show `id`.
pub(crate) fn show_url(id: u64) -> String {
    format!("{TVMAZE}/shows/{id}")
}

/// TVmaze's pictures of the show `id`.
pub(crate) fn images_url(id: u64) -> String {
    format!("{TVMAZE}/shows/{id}/images")
}

/// TVmaze's show of the IMDb id `imdb`: it answers with a redirect to the show.
pub(crate) fn imdb_url(imdb: &str) -> String {
    with_params(&format!("{TVMAZE}/lookup/shows"), &[("imdb", imdb)])
}

/// Wikidata's search for the title `query`, in Arabic or in English as its letters are.
pub(crate) fn wikidata_search_url(query: &str) -> String {
    let language = if media_match::is_arabic(query) { "ar" } else { "en" };
    let params = [
        ("action", "wbsearchentities"),
        ("search", query),
        ("language", language),
        ("uselang", language),
        ("type", "item"),
        ("limit", "7"),
        ("format", "json"),
    ];
    with_params(WIKIDATA, &params)
}

/// Wikidata's search of films only for the title `query`, in any language: a search of all
/// items buries a film under words, places and games of the same name. `known`: the best-known
/// films first, by the links to them, else the films most like the words first. A short name
/// needs both: "Brave" (2012) is 25th by its words, under "The Brave", and third by its links.
pub(crate) fn wikidata_film_search_url(query: &str, known: bool) -> String {
    let kinds: Vec<String> = media_match::FILMS.iter().map(|k| format!("P31={k}")).collect();
    let search = format!("{query} haswbstatement:{}", kinds.join("|"));
    let mut params = vec![("action", "query"), ("list", "search"), ("srsearch", search.as_str())];
    if known {
        params.push(("srsort", "incoming_links_desc"));
    }
    params.extend([("srlimit", "7"), ("format", "json")]);
    with_params(WIKIDATA, &params)
}

/// Arabic Wikipedia's search of its articles for the title `query`, with the Wikidata item of
/// each: an Arabic film is often named there as its channel names it, and not on Wikidata.
pub(crate) fn arabic_wikipedia_search_url(query: &str) -> String {
    let params = [
        ("action", "query"),
        ("generator", "search"),
        ("gsrsearch", query),
        ("gsrnamespace", "0"),
        ("gsrlimit", "5"),
        ("prop", "pageprops"),
        ("ppprop", "wikibase_item"),
        ("format", "json"),
    ];
    with_params(WIKIPEDIA_AR, &params)
}

/// Wikidata's items `ids`: their English and Arabic names, their claims, and their English
/// Wikipedia articles. An English name is often only in `mul`, the label of every language.
pub(crate) fn wikidata_entities_url(ids: &[String]) -> String {
    let ids = ids.join("|");
    let params = [
        ("action", "wbgetentities"),
        ("ids", ids.as_str()),
        ("props", "labels|aliases|claims|sitelinks"),
        ("languages", "en|mul|ar"),
        ("sitefilter", "enwiki"),
        ("format", "json"),
    ];
    with_params(WIKIDATA, &params)
}

/// The picture of the English Wikipedia article `article`, of any licence: a film's poster is
/// a non-free picture, which the query leaves out otherwise.
pub(crate) fn wikipedia_image_url(article: &str) -> String {
    let params = [
        ("action", "query"),
        ("prop", "pageimages"),
        ("piprop", "original"),
        ("pilicense", "any"),
        ("redirects", "1"),
        ("titles", article),
        ("format", "json"),
    ];
    with_params(WIKIPEDIA, &params)
}

/// A request that failed: the network, a server's error, or too many 429s. Nothing is kept,
/// so a later run asks again.
#[derive(Debug, PartialEq)]
pub(crate) struct Failed(pub String);

/// Sends the requests, one at a time and [`SPACING`] apart.
pub(crate) struct Client {
    http: Arc<dyn HttpTransport>,
    clock: Arc<dyn Clock>,
    last: Option<Instant>,
}

impl Client {
    pub fn new(http: Arc<dyn HttpTransport>, clock: Arc<dyn Clock>) -> Self {
        Self { http, clock, last: None }
    }

    /// GETs `url`, following redirects to [`HOSTS`] only. `None` for a 404.
    pub async fn get(&mut self, url: &str) -> Result<Option<Vec<u8>>, Failed> {
        let mut url = url.to_owned();
        let (mut redirects, mut tries) = (0, 0);
        loop {
            let parsed = url::Url::parse(&url).map_err(|e| Failed(format!("{url}: {e}")))?;
            if parsed.scheme() != "https" || !parsed.host_str().is_some_and(|h| HOSTS.contains(&h)) {
                return Err(Failed(format!("art comes from TVmaze, Wikidata and Wikipedia only, not {url}")));
            }
            if let Some(last) = self.last {
                self.clock.sleep_until(last + SPACING).await;
            }
            self.last = Some(self.clock.now());
            let mut request = HttpRequest::get(url.clone());
            request.headers.push(("User-Agent".into(), user_agent()));
            let response = self.http.send(request).await.map_err(|e| Failed(format!("{url}: {e}")))?;
            let header = |name: &str| {
                response.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_owned())
            };
            match response.status {
                200 => return Ok(Some(response.body)),
                404 => return Ok(None),
                429 if tries + 1 < MOST_TRIES => {
                    tries += 1;
                    let asked = header("retry-after").and_then(|s| s.parse().ok()).map(Duration::from_secs);
                    self.clock.sleep(asked.unwrap_or(BACK_OFF).min(MOST_BACK_OFF)).await;
                }
                300..=399 if redirects < MAX_REDIRECTS => {
                    redirects += 1;
                    let location = header("location").ok_or_else(|| Failed(format!("{url}: a redirect to nowhere")))?;
                    url = parsed.join(&location).map_err(|e| Failed(format!("{url}: {e}")))?.into();
                }
                status => return Err(Failed(format!("{url}: HTTP {status}"))),
            }
        }
    }

    /// GETs `url` as JSON. `None` for a 404.
    pub async fn json(&mut self, url: &str) -> Result<Option<Value>, Failed> {
        let Some(body) = self.get(url).await? else { return Ok(None) };
        serde_json::from_slice(&body).map(Some).map_err(|e| Failed(format!("{url}: {e}")))
    }

    /// GETs a search's answer as JSON. A search always answers: a 404 is a failure, not "no
    /// match".
    pub async fn search(&mut self, url: &str) -> Result<Value, Failed> {
        self.json(url).await?.ok_or_else(|| Failed(format!("{url}: HTTP 404")))
    }
}

/// What a title found: a TVmaze show or a Wikidata film, and its poster's and background's
/// bytes.
#[derive(Debug)]
pub(crate) struct Found {
    pub tvmaze: Option<u64>,
    pub wikidata: Option<String>,
    pub poster: Option<Vec<u8>>,
    pub background: Option<Vec<u8>>,
}

impl Found {
    /// The name its poster is kept by: `tvmaze-5429` or `wikidata-Q182153`.
    pub fn id(&self) -> String {
        match (&self.tvmaze, &self.wikidata) {
            (Some(show), _) => format!("tvmaze-{show}"),
            (None, Some(film)) => format!("wikidata-{film}"),
            (None, None) => String::new(),
        }
    }
}

/// Wikidata's search at `url`, whose hits `ids` reads, and the first hits' items: `Null` when
/// it found none.
async fn wikidata(client: &mut Client, url: &str, ids: fn(&Value) -> Vec<String>) -> Result<(Value, Value), Failed> {
    let search = client.search(url).await?;
    let mut ids = ids(&search);
    ids.truncate(MOST_HITS);
    if ids.is_empty() {
        return Ok((search, Value::Null));
    }
    let entities = client.search(&wikidata_entities_url(&ids)).await?;
    Ok((search, entities))
}

/// The film `wanted` names, with its poster from English Wikipedia. `None`: no film, or one
/// with no poster.
///
/// Wikidata's search of films goes first with the title's year, as a film's description names
/// its year: "Up 2009" finds the film that a search of "Up" buries. Then without the year, by
/// the words and by the links, the items of both in one request. Last, for an Arabic title,
/// Arabic Wikipedia's search of its articles.
async fn find_film(client: &mut Client, wanted: &Cleaned) -> Result<Option<Found>, Failed> {
    let mut searches: Vec<Vec<String>> = Vec::new();
    if let Some(year) = wanted.year {
        searches.push(vec![wikidata_film_search_url(&format!("{} {year}", wanted.query), false)]);
    }
    searches.push(vec![wikidata_film_search_url(&wanted.query, false), wikidata_film_search_url(&wanted.query, true)]);
    let mut picked = None;
    for urls in searches {
        let mut ids: Vec<String> = Vec::new();
        for url in urls {
            let search = client.search(&url).await?;
            for id in media_match::search_ids(&search).into_iter().take(MOST_HITS) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        picked = film_of(client, &ids, wanted).await?;
        if picked.is_some() {
            break;
        }
    }
    if picked.is_none() && media_match::is_arabic(&wanted.query) {
        let answer = client.search(&arabic_wikipedia_search_url(&wanted.query)).await?;
        picked = film_of(client, &media_match::article_ids(&answer), wanted).await?;
    }
    let Some(film) = picked else { return Ok(None) };
    let answer = client.search(&wikipedia_image_url(&film.article)).await?;
    let poster = match media_match::page_image(&answer) {
        Some(url) => client.get(&url).await?,
        None => None,
    };
    Ok(poster.map(|poster| Found { tvmaze: None, wikidata: Some(film.id), poster: Some(poster), background: None }))
}

/// The film `wanted` names, of the Wikidata items `ids`: their items come in one request.
async fn film_of(client: &mut Client, ids: &[String], wanted: &Cleaned) -> Result<Option<media_match::Film>, Failed> {
    if ids.is_empty() {
        return Ok(None);
    }
    let entities = client.search(&wikidata_entities_url(ids)).await?;
    Ok(media_match::pick_film(ids, &entities, wanted))
}

/// The show or the film `wanted` names, and its pictures. `series`: the title is an episode's
/// or a group's; else it is looked up as a film first, then as a show of the same name.
/// `None`: no match.
pub(crate) async fn find(client: &mut Client, wanted: &Cleaned, series: bool) -> Result<Option<Found>, Failed> {
    if wanted.query.is_empty() {
        return Ok(None);
    }
    if !series {
        let film = Cleaned { query: media_match::film_name(&wanted.query).to_owned(), ..wanted.clone() };
        if let Some(found) = find_film(client, &film).await? {
            return Ok(Some(found));
        }
    }
    let show = if media_match::is_arabic(&wanted.query) {
        let url = wikidata_search_url(&wanted.query);
        let (search, entities) = wikidata(client, &url, media_match::wikidata_ids).await?;
        let url = match media_match::pick_wikidata(&search, &entities, wanted) {
            Some(WikiPick::TvMaze(id)) => show_url(id),
            Some(WikiPick::Imdb(imdb)) => imdb_url(&imdb),
            None => return Ok(None),
        };
        let show = client.json(&url).await?;
        show.as_ref().and_then(media_match::read_show).filter(|s| media_match::year_fits(s, wanted.year))
    } else {
        let search = client.search(&search_url(&wanted.query)).await?;
        media_match::pick_show(&search, wanted, series)
    };
    let Some(show) = show else { return Ok(None) };
    let images = client.json(&images_url(show.id)).await?;
    let images = images.as_ref().map(media_match::pick_images).unwrap_or_default();
    let poster = match images.poster.or(show.poster) {
        Some(url) => client.get(&url).await?,
        None => None,
    };
    let background = match images.background {
        Some(url) => client.get(&url).await?,
        None => None,
    };
    Ok(Some(Found { tvmaze: Some(show.id), wikidata: None, poster, background }))
}

/// The lookups of this run: the one worker, and the cards it tried.
#[derive(Default)]
pub(crate) struct Work {
    /// The worker runs.
    running: bool,
    /// The shelf changed since the worker last read it.
    again: bool,
    /// The cards this run already looked up, by id: one that failed waits for the next run.
    tried: std::collections::BTreeSet<String>,
}

/// Looks up the art of the cards that have none, unless a lookup runs already: then it reads
/// the videos folders' cards again when it is done.
pub(crate) fn wake(core: &Core) {
    {
        let mut work = core.media().art_work();
        work.again = true;
        if std::mem::replace(&mut work.running, true) {
            return;
        }
    }
    let core = core.clone();
    tokio::spawn(async move { run(&core).await });
}

/// The cards that want art: a group or a video in a card or a folder of its own, with no cover
/// and no match yet, that this run didn't try. A "no match" from before films were looked up
/// ([`ArtMatch::films`]) is no answer: the card is looked up again. A folder whose card doesn't
/// read is left as it is.
fn wanting<'a>(shelf: &'a Shelf, work: &Work) -> Vec<&'a Item> {
    let unmatched =
        |m: &Option<ArtMatch>| m.as_ref().is_none_or(|m| m.tvmaze.is_none() && m.wikidata.is_none() && !m.films);
    shelf
        .groups
        .iter()
        .chain(&shelf.videos)
        .filter(|i| i.place != Place::Loose && i.card.art.cover.is_none() && unmatched(&i.card.art_match))
        .filter(|i| !work.tried.contains(&i.id))
        .filter(|i| i.place != Place::Bare || !i.path.join(crate::media_file::FILE).exists())
        .collect()
}

/// The text that names a video of `title` and the caption `description`: its title. A title
/// cut short with "…" gives way to the first line of the caption it came from. A title a source
/// made up, such as "CATS · 12" for a post with no text, names nothing.
fn search_text(title: String, description: &str) -> String {
    if let Some((_, number)) = title.rsplit_once(" · ")
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
    {
        return String::new();
    }
    let caption = description.lines().map(str::trim).find(|l| !l.is_empty());
    match caption {
        Some(line) if title.ends_with('…') => line.to_owned(),
        _ => title,
    }
}

/// The search for `item`: its cleaned title, and whether it is of a series. A group is, and so
/// is a video whose title marks an episode. A video whose title is only an episode's takes its
/// group's title.
fn wanted(shelf: &Shelf, item: &Item) -> (Cleaned, bool) {
    let mut cleaned = media_match::clean(&search_text(item.title(), &item.card.description));
    if cleaned.query.is_empty()
        && let Some(group) = item.group.as_deref().and_then(|g| shelf.group(g))
    {
        cleaned = Cleaned { query: media_match::clean(&group.title()).query, ..cleaned };
    }
    let series = cleaned.episode || item.card.kind == Kind::Group;
    (cleaned, series)
}

/// The search for the Media Catalog's video `v` of `source`: an episode's series when its
/// title marks one, else a film. A title that is only an episode's takes the source's title.
pub(crate) fn catalog_wanted(source: &launcher_api::VideoSource, v: &launcher_api::Video) -> Option<Cleaned> {
    let mut cleaned = media_match::clean(&search_text(v.title.clone(), &v.caption));
    if cleaned.query.is_empty() && cleaned.episode {
        let title = if source.title.is_empty() { &source.id } else { &source.title };
        cleaned.query = media_match::clean(title).query;
    }
    (!cleaned.query.is_empty()).then_some(cleaned)
}

/// The name a title goes by in what the core keeps: its query, in lowercase, its year, and
/// whether it is a series' or a film's.
pub(crate) fn title_key(wanted: &Cleaned) -> String {
    let year = wanted.year.map(|y| y.to_string()).unwrap_or_default();
    let kind = if wanted.episode { "series" } else { "film" };
    format!("{}|{year}|{kind}", wanted.query.to_lowercase())
}

/// What each title found this run, so it is looked up once: by its query, year, and whether it
/// is of a series.
type FoundByTitle = HashMap<(String, Option<u16>, bool), Option<Arc<Found>>>;

/// What `wanted` finds: from this run's lookups, else asked now. `Err` when a request failed.
async fn look_up(
    client: &mut Client,
    found: &mut FoundByTitle,
    wanted: &Cleaned,
    series: bool,
) -> Result<Option<Arc<Found>>, Failed> {
    let key = (wanted.query.to_lowercase(), wanted.year, series);
    if let Some(result) = found.get(&key) {
        return Ok(result.clone());
    }
    let result = find(client, wanted, series).await?.map(Arc::new);
    found.insert(key, result.clone());
    Ok(result)
}

async fn run(core: &Core) {
    let mut client = Client::new(core.ports().http.clone(), core.ports().clock.clone());
    // One lookup a run for each title: fifty episodes of a show cost one.
    let mut found = FoundByTitle::new();
    let dir = crate::media_cover::title_dir(core);
    let kept = dir.clone();
    let mut titles =
        tokio::task::spawn_blocking(move || crate::media_cover::read_titles(&kept)).await.unwrap_or_default();
    core.media().set_title_art(titles.posters());
    loop {
        let shelf = {
            let mut work = core.media().art_work();
            if !std::mem::take(&mut work.again) {
                work.running = false;
                return;
            }
            core.media().snapshot().shelf
        };
        let items: Vec<Item> = wanting(&shelf, &core.media().art_work()).into_iter().cloned().collect();
        let mut down = false;
        for item in items {
            core.media().art_work().tried.insert(item.id.clone());
            let (cleaned, series) = wanted(&shelf, &item);
            match look_up(&mut client, &mut found, &cleaned, series).await {
                Ok(result) => keep(core, &item.id, result).await,
                Err(Failed(error)) => {
                    // The network is likely down: the other cards wait for the next change.
                    tracing::info!(item = %item.id, %error, "a video's art didn't load");
                    down = true;
                    break;
                }
            }
        }
        if !down {
            titles = catalog(core, &mut client, &mut found, &dir, titles).await;
        }
    }
}

/// Looks up the series or the film of the Media Catalog's cards that no title found yet, and
/// keeps what each found in `dir`. Stops at the first request that fails. Returns what is kept.
async fn catalog(
    core: &Core,
    client: &mut Client,
    found: &mut FoundByTitle,
    dir: &std::path::Path,
    mut kept: crate::media_cover::TitleArt,
) -> crate::media_cover::TitleArt {
    let snapshot = core.media().snapshot();
    let mut titles: Vec<(String, Cleaned)> = Vec::new();
    for listed in snapshot.sources.iter() {
        for video in listed.source.videos.iter().filter(|v| !v.poster) {
            let Some(wanted) = catalog_wanted(&listed.source, video) else { continue };
            let key = title_key(&wanted);
            if !kept.titles.contains_key(&key) && !titles.iter().any(|(k, _)| k == &key) {
                titles.push((key, wanted));
            }
        }
    }
    for (key, wanted) in titles {
        if !core.media().art_work().tried.insert(format!("title:{key}")) {
            continue;
        }
        let result = match look_up(client, found, &wanted, wanted.episode).await {
            Ok(result) => result,
            Err(Failed(error)) => {
                tracing::info!(title = %wanted.query, %error, "a title's art didn't load");
                break;
            }
        };
        let id = result.as_ref().map(|f| f.id());
        let poster = result.and_then(|f| f.poster.clone());
        let at = dir.to_owned();
        let (art, done) = tokio::task::spawn_blocking(move || {
            let done = crate::media_cover::keep_title(&at, &mut kept, &key, id.as_deref(), poster.as_deref());
            (kept, done)
        })
        .await
        // The task failed with the art in it: what is kept on disk stands in.
        .unwrap_or_else(|e| (crate::media_cover::read_titles(dir), Err(std::io::Error::other(e.to_string()))));
        kept = art;
        if let Err(e) = done {
            tracing::debug!(error = %e, "a title's art wasn't kept");
        }
        core.media().set_title_art(kept.posters());
    }
    kept
}

/// Writes what the lookup of `id` found into its card, then reads the videos folders again.
async fn keep(core: &Core, id: &str, found: Option<Arc<Found>>) {
    let matched = ArtMatch {
        tvmaze: found.as_ref().and_then(|f| f.tvmaze),
        wikidata: found.as_ref().and_then(|f| f.wikidata.clone()),
        films: true,
    };
    let poster = found.as_ref().and_then(|f| f.poster.clone());
    let background = found.as_ref().and_then(|f| f.background.clone());
    // A fresh shelf: the player may have set a cover while the lookup ran.
    let shelf = core.media().snapshot().shelf;
    let id = id.to_owned();
    let done = crate::media::blocking(move || media_library::set_found(&shelf, &id, matched, poster, background));
    if let Err(e) = done.await {
        tracing::debug!(error = %e, "a video's art wasn't kept");
    }
    crate::media::rescan(core).await;
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use futures::future::BoxFuture;
    use futures::stream::BoxStream;
    use futures::{FutureExt, StreamExt};
    use launcher_api::{HttpResponse, PluginResult};

    use super::*;
    use crate::ports::Opened;

    /// A clock that moves only when something sleeps, and keeps each sleep.
    struct StubClock {
        now: Mutex<Instant>,
        slept: Mutex<Vec<Duration>>,
    }

    impl Clock for StubClock {
        fn now(&self) -> Instant {
            *self.now.lock().unwrap()
        }

        fn sleep(&self, wait: Duration) -> BoxFuture<'static, ()> {
            *self.now.lock().unwrap() += wait;
            self.slept.lock().unwrap().push(wait);
            async {}.boxed()
        }

        fn interval(&self, _every: Duration) -> BoxStream<'static, ()> {
            futures::stream::empty().boxed()
        }
    }

    /// A server with a queue of answers for each address, and every request it got.
    #[derive(Default)]
    struct StubHttp {
        answers: Mutex<HashMap<String, VecDeque<HttpResponse>>>,
        sent: Mutex<Vec<HttpRequest>>,
    }

    impl StubHttp {
        fn answer(&self, url: &str, status: u16, headers: &[(&str, &str)], body: &[u8]) {
            let headers = headers.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
            let response = HttpResponse { status, headers, body: body.to_vec() };
            self.answers.lock().unwrap().entry(url.to_owned()).or_default().push_back(response);
        }

        fn urls(&self) -> Vec<String> {
            self.sent.lock().unwrap().iter().map(|r| r.url.clone()).collect()
        }
    }

    #[async_trait::async_trait]
    impl HttpTransport for StubHttp {
        async fn send(&self, request: HttpRequest) -> PluginResult<HttpResponse> {
            let answer = self.answers.lock().unwrap().get_mut(&request.url).and_then(VecDeque::pop_front);
            self.sent.lock().unwrap().push(request);
            Ok(answer.unwrap_or(HttpResponse { status: 404, headers: Vec::new(), body: Vec::new() }))
        }

        async fn open(&self, url: &str, _offset: u64) -> PluginResult<Opened> {
            Err(launcher_api::PluginError::Network(format!("no downloads here: {url}")))
        }
    }

    fn client() -> (Client, Arc<StubHttp>, Arc<StubClock>) {
        let http = Arc::new(StubHttp::default());
        let clock = Arc::new(StubClock { now: Mutex::new(Instant::now()), slept: Mutex::new(Vec::new()) });
        (Client::new(http.clone(), clock.clone()), http, clock)
    }

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/../../tests/fixtures/media_art/{name}.json", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3];

    fn item(card: crate::media_file::MediaFile, group: Option<&str>) -> Item {
        Item {
            id: card.title.clone(),
            path: std::path::PathBuf::from(&card.title),
            root: 0,
            card,
            place: Place::Card,
            group: group.map(str::to_owned),
            size: None,
            modified: None,
        }
    }

    #[test]
    fn a_card_s_search_comes_from_its_title_its_caption_or_its_group() {
        use crate::media_file::MediaFile;
        let shelf = Shelf { groups: vec![item(MediaFile::group("Detective Conan"), None)], ..Shelf::default() };
        let search = |card: MediaFile, group: Option<&str>| wanted(&shelf, &item(card, group));

        let (cleaned, series) = search(MediaFile::group("Detective Conan"), None);
        assert_eq!((cleaned.query.as_str(), series), ("Detective Conan", true), "a group is of a series");
        let (cleaned, series) = search(MediaFile::video("Episode 5", "e5.mp4"), Some("Detective Conan"));
        assert_eq!((cleaned.query.as_str(), series), ("Detective Conan", true), "an episode alone takes its group's");
        let (cleaned, series) = search(MediaFile::video("Friends", "f.mp4"), Some("Detective Conan"));
        assert_eq!((cleaned.query.as_str(), series), ("Friends", false), "no marker: the name must be the same");

        let mut cut = MediaFile::video("Detective Conan S01E02 the long title of the…", "c.mp4");
        cut.description = "\nDetective Conan S01E02 the long title of the episode\nmore".into();
        assert_eq!(search(cut, None).0.query, "Detective Conan");
        assert_eq!(search(MediaFile::video("CATS · 12", "c.mp4"), None).0.query, "", "a made-up title names nothing");
    }

    #[tokio::test]
    async fn each_request_names_the_program_and_its_project_page() {
        let (mut client, http, _) = client();
        http.answer(&show_url(1), 200, &[], b"{}");
        client.get(&show_url(1)).await.unwrap();
        let sent = http.sent.lock().unwrap();
        let agent = sent[0].headers.iter().find(|(k, _)| k == "User-Agent").map(|(_, v)| v.clone()).unwrap();
        let brand = launcher_api::brand::IDS_BINARY;
        assert!(agent.starts_with(&format!("{brand}/{}", env!("CARGO_PKG_VERSION"))), "{agent}");
        assert!(agent.contains(&format!("https://github.com/{}", launcher_api::brand::IDS_UPDATE_REPO)), "{agent}");
    }

    #[tokio::test]
    async fn a_429_waits_and_asks_again() {
        let (mut client, http, clock) = client();
        http.answer(&show_url(1), 429, &[("Retry-After", "5")], b"");
        http.answer(&show_url(1), 429, &[], b"");
        http.answer(&show_url(1), 200, &[], b"{}");
        assert_eq!(client.get(&show_url(1)).await, Ok(Some(b"{}".to_vec())));
        let slept = clock.slept.lock().unwrap().clone();
        assert!(slept.contains(&Duration::from_secs(5)), "as the server asked: {slept:?}");
        assert!(slept.contains(&BACK_OFF), "else its own wait: {slept:?}");
    }

    #[tokio::test]
    async fn too_many_429s_fail() {
        let (mut client, http, _) = client();
        for _ in 0..MOST_TRIES {
            http.answer(&show_url(1), 429, &[], b"");
        }
        assert!(client.get(&show_url(1)).await.is_err());
    }

    #[tokio::test]
    async fn requests_go_a_second_apart() {
        let (mut client, _, clock) = client();
        let start = clock.now();
        for id in 1..=3 {
            let _ = client.get(&show_url(id)).await;
        }
        assert!(clock.now() - start >= 2 * SPACING);
    }

    #[tokio::test]
    async fn a_redirect_goes_only_to_the_art_s_hosts() {
        let (mut client, http, _) = client();
        http.answer(&imdb_url("tt1"), 301, &[("Location", "https://api.tvmaze.com/shows/7")], b"");
        http.answer(&show_url(7), 200, &[], b"{}");
        assert_eq!(client.get(&imdb_url("tt1")).await, Ok(Some(b"{}".to_vec())));
        http.answer(&show_url(8), 302, &[("Location", "https://example.org/x")], b"");
        assert!(client.get(&show_url(8)).await.is_err());
        assert!(!http.urls().iter().any(|u| u.contains("example.org")));
    }

    #[tokio::test]
    async fn an_episode_brings_its_show_s_poster_and_background() {
        let (mut client, http, _) = client();
        let cleaned = media_match::clean("Detective Conan S01E02 1080p");
        http.answer(&search_url("Detective Conan"), 200, &[], &fixture("search-detective-conan"));
        http.answer(&images_url(5429), 200, &[], &fixture("images-5429"));
        let poster = "https://static.tvmaze.com/uploads/images/original_untouched/646/1616242.jpg";
        let background = "https://static.tvmaze.com/uploads/images/original_untouched/222/556839.jpg";
        http.answer(poster, 200, &[], JPEG);
        http.answer(background, 200, &[], JPEG);
        let found = find(&mut client, &cleaned, true).await.unwrap().unwrap();
        assert_eq!(found.tvmaze, Some(5429));
        assert_eq!(found.id(), "tvmaze-5429");
        assert_eq!((found.poster.as_deref(), found.background.as_deref()), (Some(JPEG), Some(JPEG)));
    }

    #[tokio::test]
    async fn an_arabic_title_goes_through_wikidata_to_tvmaze() {
        let (mut client, http, _) = client();
        let cleaned = media_match::clean("المحقق كونان الحلقة 5");
        let search = fixture("wikidata-search-conan");
        http.answer(&wikidata_search_url("المحقق كونان"), 200, &[], &search);
        let ids = media_match::wikidata_ids(&serde_json::from_slice(&search).unwrap());
        http.answer(&wikidata_entities_url(&ids), 200, &[], &fixture("wikidata-entities-conan"));
        http.answer(&show_url(5429), 200, &[], &fixture("show-5429"));
        let found = find(&mut client, &cleaned, true).await.unwrap().unwrap();
        assert_eq!(found.tvmaze, Some(5429));
        assert_eq!(found.poster, None, "the fake server has no pictures");
    }

    #[tokio::test]
    async fn a_film_wikidata_doesn_t_know_finds_no_show_and_a_server_error_fails() {
        let (mut client, http, _) = client();
        let film = media_match::clean("The Shawshank Redemption 1994");
        // With the year first, then without it, by the words and by the links.
        let none = br#"{"query": {"search": []}}"#;
        http.answer(&wikidata_film_search_url("The Shawshank Redemption 1994", false), 200, &[], none);
        http.answer(&wikidata_film_search_url("The Shawshank Redemption", false), 200, &[], none);
        http.answer(&wikidata_film_search_url("The Shawshank Redemption", true), 200, &[], none);
        http.answer(&search_url("The Shawshank Redemption"), 200, &[], &fixture("search-the-shawshank-redemption"));
        assert!(find(&mut client, &film, false).await.unwrap().is_none());
        http.answer(&wikidata_film_search_url("The Shawshank Redemption", false), 503, &[], b"");
        assert!(find(&mut client, &film, false).await.is_err(), "not kept as no match");
    }

    #[tokio::test]
    async fn an_arabic_film_wikidata_misses_is_found_through_arabic_wikipedia() {
        let (mut client, http, _) = client();
        let film = media_match::clean("فيلم اوليفر وشركاه مدبلج");
        let none = br#"{"query": {"search": []}}"#;
        http.answer(&wikidata_film_search_url("اوليفر وشركاه", false), 200, &[], none);
        http.answer(&wikidata_film_search_url("اوليفر وشركاه", true), 200, &[], none);
        let articles = r#"{"query": {"pages": {"9": {"index": 1, "title": "أوليفر وشركاه", "pageprops": {"wikibase_item": "Q216929"}}}}}"#;
        http.answer(&arabic_wikipedia_search_url("اوليفر وشركاه"), 200, &[], articles.as_bytes());
        let entities = r#"{"entities": {"Q216929": {
            "labels": {"ar": {"value": "أوليفر وشركاه"}, "mul": {"value": "Oliver & Company"}},
            "claims": {"P31": [{"rank": "normal", "mainsnak": {"datavalue": {"value": {"id": "Q202866"}}}}]},
            "sitelinks": {"enwiki": {"title": "Oliver & Company"}}
        }}}"#;
        http.answer(&wikidata_entities_url(&["Q216929".to_owned()]), 200, &[], entities.as_bytes());
        let poster = "https://upload.wikimedia.org/wikipedia/en/2/2b/Oliver_and_company.jpg";
        let answer = format!(r#"{{"query": {{"pages": {{"1": {{"original": {{"source": "{poster}"}}}}}}}}}}"#);
        http.answer(&wikipedia_image_url("Oliver & Company"), 200, &[], answer.as_bytes());
        http.answer(poster, 200, &[], JPEG);
        let found = find(&mut client, &film, false).await.unwrap().unwrap();
        assert_eq!(found.id(), "wikidata-Q216929");
        assert_eq!(found.poster.as_deref(), Some(JPEG));
    }

    #[tokio::test]
    async fn a_film_brings_its_poster_from_its_english_wikipedia_article() {
        let (mut client, http, _) = client();
        // Its English name is only in `mul`, the label of every language, as Wikidata keeps it.
        let film = media_match::clean("Cars 1 بدون ترجمة صوت انجليزي");
        let search = br#"{"query": {"search": [{"title": "Q182153"}]}}"#;
        http.answer(&wikidata_film_search_url("Cars", false), 200, &[], search);
        http.answer(&wikidata_film_search_url("Cars", true), 200, &[], search);
        let entities = br#"{"entities": {"Q182153": {
            "labels": {"mul": {"value": "Cars"}},
            "claims": {"P31": [{"rank": "normal", "mainsnak": {"datavalue": {"value": {"id": "Q202866"}}}}]},
            "sitelinks": {"enwiki": {"title": "Cars (film)"}}
        }}}"#;
        http.answer(&wikidata_entities_url(&["Q182153".to_owned()]), 200, &[], entities);
        let poster = "https://upload.wikimedia.org/wikipedia/en/3/34/Cars_2006.jpg";
        let answer = format!(r#"{{"query": {{"pages": {{"920613": {{"original": {{"source": "{poster}"}}}}}}}}}}"#);
        http.answer(&wikipedia_image_url("Cars (film)"), 200, &[], answer.as_bytes());
        http.answer(poster, 200, &[], JPEG);
        let found = find(&mut client, &film, false).await.unwrap().unwrap();
        assert_eq!(found.id(), "wikidata-Q182153");
        assert_eq!(found.poster.as_deref(), Some(JPEG));
        assert!(wikipedia_image_url("Cars (film)").contains("pilicense=any"), "a poster is a non-free picture");
    }
}
