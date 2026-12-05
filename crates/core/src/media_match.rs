//! How a video's title finds its show or its film: the title cleaned of what isn't its name,
//! and the answers of TVmaze and Wikidata read into a show, a film, or no match. Nothing here asks the
//! network: [`crate::media_art`] does, and gives the answers to these functions.

use serde_json::Value;

/// A title, cleaned for a search.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Cleaned {
    /// The name to search for.
    pub query: String,
    /// A year the title holds. It filters the answers and is not part of the query.
    pub year: Option<u16>,
    /// The title marks an episode, such as "Episode 12" or "S01E02": it is of a series.
    pub episode: bool,
}

/// A show of TVmaze.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Show {
    pub id: u64,
    pub name: String,
    /// The years it started and ended. `ended` is `None` while it runs.
    pub premiered: Option<u16>,
    pub ended: Option<u16>,
    /// Its main poster's address.
    pub poster: Option<String>,
}

/// What a Wikidata item says of the show, to find it on TVmaze.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WikiPick {
    /// Its TVmaze id (P8600).
    TvMaze(u64),
    /// Its IMDb id (P345).
    Imdb(String),
}

/// A film of Wikidata, whose poster is on English Wikipedia.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Film {
    /// Its Wikidata id, such as `Q182153`.
    pub id: String,
    /// The title of its article on English Wikipedia.
    pub article: String,
}

/// A show's pictures: the addresses of its poster and its background.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Images {
    pub poster: Option<String>,
    pub background: Option<String>,
}

/// The video files' extensions a title may end with.
const EXTENSIONS: [&str; 11] = ["mp4", "mkv", "avi", "mov", "webm", "m4v", "ts", "wmv", "flv", "mpg", "mpeg"];

/// Words of a quality or a source, not of a name. Compared in lowercase.
const TAGS: [&str; 48] = [
    "hd", "sd", "2160p", "1440p", "1080p", "1080i", "720p", "576p", "480p", "360p", "4k", "8k", "uhd", "fhd", "hdr",
    "hdr10", "x264", "x265", "h264", "h265", "hevc", "avc", "av1", "10bit", "8bit", "web", "dl", "webdl", "webrip",
    "bluray", "bdrip", "brrip", "dvdrip", "hdrip", "hdtv", "aac", "ac3", "dts", "ddp5", "dd5", "atmos", "remux", "nf",
    "amzn", "mp4", "mkv", "avi", "webm",
];

/// Words a channel adds to a title that are not its name: "film", "dubbed", "subtitled",
/// "Standard Arabic", "no subtitles", "audio", "English", "Arabic", "full", "copy".
const NOISE: [&str; 40] = [
    "فيلم",
    "فلم",
    "الفيلم",
    "الفلم",
    "افلام",
    "أفلام",
    "مدبلج",
    "مدبلجة",
    "مدبلجه",
    "مترجم",
    "مترجمة",
    "مترجمه",
    "فصحى",
    "فصحي",
    "بدون",
    "ترجمة",
    "ترجمه",
    "صوت",
    "انجليزي",
    "إنجليزي",
    "الانجليزي",
    "الإنجليزي",
    "عربي",
    "بالعربي",
    "العربي",
    "كامل",
    "كاملة",
    "كامله",
    "نسخة",
    "نسخه",
    "مصري",
    "مصرى",
    "انجليزية",
    "إنجليزية",
    "سبيستون",
    "تريلر",
    "اعلان",
    "dubbed",
    "subbed",
    "dub",
];

/// Words that come before an episode's or a season's number.
const MARKERS: [&str; 10] = ["episode", "ep", "eps", "season", "الحلقة", "حلقة", "الحلقه", "حلقه", "الموسم", "موسم"];

/// The least likeness of a show's name to the query, for an episode or a group. A title alone
/// may be a film's: then the name must be the same.
const SERIES_FLOOR: f64 = 0.8;

/// Cleans a video's title for a search: the first line, without @handles, links, brackets,
/// emoji, the file's extension, and quality and source tags. Dots, as in "The.Show.S01E02",
/// part words. An episode marker ends the name: what comes after it is the episode's. So does a
/// number before a colon or a bar, as in "The Show 29: The Angel". A year that isn't the first
/// word becomes the filter.
pub(crate) fn clean(text: &str) -> Cleaned {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    let words: Vec<&str> = line
        .split_whitespace()
        .filter(|w| !w.starts_with('@') && !w.starts_with('#') && !w.contains("://") && !w.starts_with("www."))
        .collect();
    let mut line = words.join(" ");
    if let Some((stem, extension)) = line.rsplit_once('.')
        && EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
    {
        line = stem.to_owned();
    }
    let line: String = line.chars().map(ascii_digit).collect();
    let (line, mut year) = without_brackets(&line);
    let line: String = line
        .chars()
        .filter(|c| !is_arabic_mark(*c))
        .flat_map(|c| match c {
            c if c.is_alphanumeric() || c == '&' || c == '\'' => [c, '\0', '\0'],
            // A colon or a bar stays a token of its own: it ends an episode's number.
            ':' | '|' => [' ', SEPARATOR, ' '],
            _ => [' ', '\0', '\0'],
        })
        .filter(|c| *c != '\0')
        .collect();
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let mut kept: Vec<&str> = Vec::new();
    let mut episode = false;
    let mut at = 0;
    while at < tokens.len() {
        let token = tokens[at];
        if token == SEPARATOR.to_string() {
            at += 1;
            // "The Show 29: The Angel": the number is the episode's.
            if kept.len() >= 2 && kept.last().is_some_and(|n| is_episode_number(n)) {
                kept.pop();
                episode = true;
                break;
            }
            continue;
        }
        let lower = token.to_lowercase();
        if let Some(length) = marker(&lower, tokens.get(at + 1).copied()) {
            episode = true;
            if !kept.is_empty() {
                break;
            }
            at += length;
            continue;
        }
        at += 1;
        if TAGS.contains(&lower.as_str()) || NOISE.contains(&lower.as_str()) || is_resolution(&lower) {
            continue;
        }
        if !kept.is_empty()
            && let Some(found) = as_year(token)
        {
            year = Some(found);
            continue;
        }
        kept.push(token);
    }
    // "Cars 1 بدون ترجمة", "الفار الطباخ Ratatouille": a title in both scripts names its work
    // in the Latin part, its own name, which finds it in more places. A tag is no Latin part:
    // "المحقق كونان HD" stays Arabic.
    if kept.iter().any(|t| t.chars().any(|c| c.is_ascii_alphabetic())) {
        kept.retain(|t| !is_arabic(t));
    }
    Cleaned { query: kept.join(" "), year, episode }
}

/// The token a colon or a bar becomes in [`clean`].
const SEPARATOR: char = ':';

/// A number of one to four digits that isn't a year.
fn is_episode_number(token: &str) -> bool {
    (1..=4).contains(&token.len()) && token.chars().all(|c| c.is_ascii_digit()) && as_year(token).is_none()
}

/// An Arabic-Indic digit as its ASCII digit; any other character as it is.
fn ascii_digit(c: char) -> char {
    let from = |zero: u32| char::from_digit(c as u32 - zero, 10).unwrap_or(c);
    match c {
        '\u{0660}'..='\u{0669}' => from(0x0660),
        '\u{06F0}'..='\u{06F9}' => from(0x06F0),
        _ => c,
    }
}

/// An Arabic vowel sign or the stretch sign: it goes, so a word stays one word.
fn is_arabic_mark(c: char) -> bool {
    matches!(c, '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{0640}')
}

/// `line` with each bracket and what it holds made a space, and the year a bracket held.
fn without_brackets(line: &str) -> (String, Option<u16>) {
    let mut out = String::new();
    let mut year = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        let close = match c {
            '[' => ']',
            '(' => ')',
            '{' => '}',
            '【' => '】',
            _ => {
                out.push(c);
                continue;
            }
        };
        let inside: String = chars.by_ref().take_while(|&d| d != close).collect();
        if let Some(found) = as_year(inside.trim()) {
            year = Some(found);
        }
        out.push(' ');
    }
    (out, year)
}

/// A year from 1900 to 2099, written alone.
fn as_year(token: &str) -> Option<u16> {
    let year: u16 = token.parse().ok().filter(|_| token.len() == 4)?;
    (1900..=2099).contains(&year).then_some(year)
}

/// `1080p` and its kind.
fn is_resolution(token: &str) -> bool {
    let digits = token.trim_end_matches(['p', 'i']);
    digits.len() < token.len() && (3..=4).contains(&digits.len()) && digits.chars().all(|c| c.is_ascii_digit())
}

/// How many tokens an episode marker at `token` takes, with `next` the token after it:
/// `S01E02`, `S01`, `E12`, `Ep12`, `Episode 12`, `الحلقة 5`. `None` when it is no marker.
fn marker(token: &str, next: Option<&str>) -> Option<usize> {
    let number = |s: &str| !s.is_empty() && s.len() <= 4 && s.chars().all(|c| c.is_ascii_digit());
    if let Some(rest) = token.strip_prefix('s') {
        let (season, episode) = rest.split_once('e').unwrap_or((rest, "1"));
        if number(season) && number(episode) {
            return Some(1);
        }
    }
    if token.strip_prefix("ep").or_else(|| token.strip_prefix('e')).is_some_and(number) {
        return Some(1);
    }
    for word in MARKERS {
        if token == word && next.is_some_and(number) {
            return Some(2);
        }
        if token.strip_prefix(word).is_some_and(number) {
            return Some(1);
        }
    }
    None
}

/// The text has Arabic letters.
pub(crate) fn is_arabic(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c, '\u{0600}'..='\u{06FF}' | '\u{0750}'..='\u{077F}' | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
    })
}

/// A name as it is compared: lowercase, `&` as "and", letters and digits only, and no "the"
/// at its start.
fn normal(name: &str) -> String {
    let name = plain(name);
    let words: Vec<&str> = name.split_whitespace().collect();
    let words = match words.split_first() {
        Some((&"the", rest)) if !rest.is_empty() => rest,
        _ => &words[..],
    };
    words.join(" ")
}

/// A name in lowercase, its words split by spaces only, "&" as "and", Arabic-Indic digits as
/// digits, and Arabic letters of more than one spelling as one: أ, إ and آ as ا, ة as ه, and ى
/// as ي. Arabic marks go.
fn plain(name: &str) -> String {
    let name = name.to_lowercase().replace('&', " and ");
    let name: String = name
        .chars()
        .filter(|c| !is_arabic_mark(*c))
        .map(|c| match c {
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            'ة' => 'ه',
            'ى' => 'ي',
            '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
            c if c.is_alphanumeric() => c,
            _ => ' ',
        })
        .collect();
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// How alike two names are, from 0 to 1: the share of letter pairs they have in common (the
/// Dice coefficient), on the names as [`normal`] makes them.
pub(crate) fn similarity(a: &str, b: &str) -> f64 {
    let (a, b) = (normal(a), normal(b));
    if a == b {
        return if a.is_empty() { 0.0 } else { 1.0 };
    }
    let pairs = |s: &str| {
        let chars: Vec<char> = s.chars().collect();
        chars.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>()
    };
    let (left, mut right) = (pairs(&a), pairs(&b));
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let total = (left.len() + right.len()) as f64;
    let mut common = 0;
    for pair in &left {
        if let Some(at) = right.iter().position(|p| p == pair) {
            right.swap_remove(at);
            common += 1;
        }
    }
    2.0 * f64::from(common) / total
}

/// The year of a date such as "1996-01-08", or Wikidata's "+2006-06-09T00:00:00Z".
fn year_of(date: &Value) -> Option<u16> {
    date.as_str()?.trim_start_matches('+').get(..4)?.parse().ok()
}

/// A show from TVmaze's answer for it (`/shows/{id}`), or from a search's hit.
pub(crate) fn read_show(json: &Value) -> Option<Show> {
    Some(Show {
        id: json["id"].as_u64()?,
        name: json["name"].as_str()?.to_owned(),
        premiered: year_of(&json["premiered"]),
        ended: year_of(&json["ended"]),
        poster: json["image"]["original"].as_str().map(str::to_owned),
    })
}

/// The show ran in `year`, or no year is asked for.
pub(crate) fn year_fits(show: &Show, year: Option<u16>) -> bool {
    let Some(year) = year else { return true };
    show.premiered.is_some_and(|start| start <= year && show.ended.is_none_or(|end| year <= end))
}

/// The show of TVmaze's search (`/search/shows`) that `wanted` names: the most alike name,
/// above a floor, that ran in the year asked for. `series`: the title is an episode's or a
/// group's; else the name must be the same.
pub(crate) fn pick_show(search: &Value, wanted: &Cleaned, series: bool) -> Option<Show> {
    let floor = if series { SERIES_FLOOR } else { 1.0 };
    let mut best: Option<(f64, Show)> = None;
    for hit in search.as_array()? {
        let Some(show) = read_show(&hit["show"]) else { continue };
        let alike = similarity(&wanted.query, &show.name);
        if alike + 1e-9 < floor || !year_fits(&show, wanted.year) {
            continue;
        }
        if best.as_ref().is_none_or(|(most, _)| alike > *most) {
            best = Some((alike, show));
        }
    }
    best.map(|(_, show)| show)
}

/// The kinds of a TV series on Wikidata (P31): television series, anime television series,
/// animated television series, animated series, web series, soap opera, miniseries.
const SERIES: [&str; 7] = ["Q5398426", "Q63952888", "Q117467246", "Q581714", "Q526877", "Q23739", "Q1259759"];
/// The kinds of a film: film, animated feature film, animated film, television film.
pub(crate) const FILMS: [&str; 4] = ["Q11424", "Q29168811", "Q202866", "Q506240"];

/// The ids of a Wikidata search's hits (`wbsearchentities`), in its order.
pub(crate) fn wikidata_ids(search: &Value) -> Vec<String> {
    let hits = search["search"].as_array().map(Vec::as_slice).unwrap_or_default();
    hits.iter().filter_map(|hit| hit["id"].as_str().map(str::to_owned)).collect()
}

/// The values of an item's claim `property`, but not a deprecated one.
fn claims<'a>(entity: &'a Value, property: &str) -> impl Iterator<Item = &'a Value> {
    let all = entity["claims"][property].as_array().map(Vec::as_slice).unwrap_or_default();
    all.iter().filter(|c| c["rank"] != "deprecated").map(|c| &c["mainsnak"]["datavalue"]["value"])
}

/// The work an Arabic title names, from a Wikidata search and its items (`wbgetentities`):
/// the first hit whose label is like the title and that is a film or a TV series. A TV series
/// gives its TVmaze id, else its IMDb id. A film, or a series with neither id, gives nothing:
/// films have no source of art.
pub(crate) fn pick_wikidata(search: &Value, entities: &Value, wanted: &Cleaned) -> Option<WikiPick> {
    for hit in search["search"].as_array()? {
        let Some(id) = hit["id"].as_str() else { continue };
        let label = hit["match"]["text"].as_str().or_else(|| hit["label"].as_str()).unwrap_or_default();
        if similarity(&wanted.query, label) < SERIES_FLOOR {
            continue;
        }
        let entity = &entities["entities"][id];
        let kinds: Vec<&str> = claims(entity, "P31").filter_map(|v| v["id"].as_str()).collect();
        if kinds.iter().any(|k| SERIES.contains(k)) {
            let tvmaze = claims(entity, "P8600").find_map(|v| v.as_str()?.parse().ok()).map(WikiPick::TvMaze);
            let imdb = || {
                claims(entity, "P345")
                    .find_map(|v| v.as_str().filter(|s| s.starts_with("tt")).map(|s| WikiPick::Imdb(s.to_owned())))
            };
            return tvmaze.or_else(imdb);
        }
        if kinds.iter().any(|k| FILMS.contains(k)) {
            return None;
        }
    }
    None
}

/// The ids of the hits of Wikidata's full-text search (`list=search`), in its order.
pub(crate) fn search_ids(search: &Value) -> Vec<String> {
    let hits = search["query"]["search"].as_array().map(Vec::as_slice).unwrap_or_default();
    hits.iter().filter_map(|hit| hit["title"].as_str().map(str::to_owned)).collect()
}

/// The names of a Wikidata item, in English and Arabic: its labels and its aliases. Wikidata
/// keeps many English names only in `mul`, the label of every language, as "Cars 2".
fn names(entity: &Value) -> Vec<&str> {
    let mut names = Vec::new();
    for language in ["en", "mul", "ar"] {
        names.extend(entity["labels"][language]["value"].as_str());
        let aliases = entity["aliases"][language].as_array().map(Vec::as_slice).unwrap_or_default();
        names.extend(aliases.iter().filter_map(|a| a["value"].as_str()));
    }
    names
}

/// The film a title names, of the Wikidata items `ids`, in the order of the searches that
/// found them, and `entities`, their items (`wbgetentities` with their names, claims and
/// English Wikipedia articles). A film must have an article on English Wikipedia, and one of
/// its names, or its part before a colon, must be the title's, with the same numbers. Its main
/// names must have the title's numbers too: "Despicable Me" is not "Despicable Me 3", which
/// goes by "Despicable Me Three" as well. With a year in the title, a name like the title's
/// does, and the film must have come out within a year of it.
///
/// Of the films that fit, one whose main name is the title's, "The" too, comes first, then one
/// with another name that is: "Brave" is not "The Brave", whose other name is "Brave". With no
/// year, two films that fit as well are no match: which "The Sea Beast" the title names isn't
/// known. A wrong poster is worse than none.
pub(crate) fn pick_film(ids: &[String], entities: &Value, wanted: &Cleaned) -> Option<Film> {
    let floor = if wanted.year.is_some() { SERIES_FLOOR } else { 1.0 };
    let numbers = numbers_in(&wanted.query);
    let title = plain(&wanted.query);
    // Each film that fits, with 2 when a main name is the title's, 1 when another name is.
    let mut fits: Vec<(Film, u8)> = Vec::new();
    for id in ids {
        let entity = &entities["entities"][id.as_str()];
        // "Hotel Transylvania 3: Summer Vacation" is named by its part before the colon too.
        let alike: Vec<&str> = names(entity)
            .into_iter()
            .flat_map(|name| [name, name.split(':').next().unwrap_or(name).trim()])
            .filter(|name| numbers_in(name) == numbers && similarity(&wanted.query, name) + 1e-9 >= floor)
            .collect();
        if alike.is_empty() {
            continue;
        }
        let labels = labels(entity);
        if labels.iter().any(|label| !numbers_in(label).is_empty() && numbers_in(label) != numbers) {
            continue;
        }
        if !claims(entity, "P31").filter_map(|v| v["id"].as_str()).any(|k| FILMS.contains(&k)) {
            continue;
        }
        if let Some(year) = wanted.year
            && !claims(entity, "P577").filter_map(|v| year_of(&v["time"])).any(|y| y.abs_diff(year) <= 1)
        {
            continue;
        }
        let Some(article) = entity["sitelinks"]["enwiki"]["title"].as_str() else { continue };
        let rank = if labels.iter().any(|label| plain(label) == title) {
            2
        } else if alike.iter().any(|name| plain(name) == title) {
            1
        } else {
            0
        };
        if !fits.iter().any(|(film, _)| &film.id == id) {
            fits.push((Film { id: id.clone(), article: article.to_owned() }, rank));
        }
    }
    let best = fits.iter().map(|(_, rank)| *rank).max()?;
    let mut top = fits.into_iter().filter(|(_, rank)| *rank == best);
    let first = top.next()?;
    if wanted.year.is_none() && top.next().is_some() {
        return None;
    }
    Some(first.0)
}

/// The main names of a Wikidata item: its labels in English, in every language (`mul`), and in
/// Arabic.
fn labels(entity: &Value) -> Vec<&str> {
    ["en", "mul", "ar"].iter().filter_map(|language| entity["labels"][language]["value"].as_str()).collect()
}

/// The numbers of a name, in order: "Frozen 2" has 2, "أنا الحقير ٣" 3, "Up" none.
fn numbers_in(name: &str) -> Vec<String> {
    plain(name).split_whitespace().filter(|w| w.chars().all(|c| c.is_ascii_digit())).map(str::to_owned).collect()
}

/// The Wikidata items of Arabic Wikipedia's articles, from a search that asks for their
/// `wikibase_item` (`generator=search` with `prop=pageprops`), in the search's order.
pub(crate) fn article_ids(answer: &Value) -> Vec<String> {
    let mut pages: Vec<&Value> = answer["query"]["pages"].as_object().map(|p| p.values().collect()).unwrap_or_default();
    pages.sort_by_key(|page| page["index"].as_u64().unwrap_or(u64::MAX));
    pages.iter().filter_map(|page| page["pageprops"]["wikibase_item"].as_str().map(str::to_owned)).collect()
}

/// The name a film goes by in a search: a channel's "Cars 1" for the first film is "Cars".
pub(crate) fn film_name(query: &str) -> &str {
    query.strip_suffix(" 1").filter(|name| !name.trim().is_empty()).unwrap_or(query)
}

/// The address of the picture of an English Wikipedia article, from the answer of its
/// `pageimages` query: for a film, its poster.
pub(crate) fn page_image(answer: &Value) -> Option<String> {
    let pages = answer["query"]["pages"].as_object()?;
    pages.values().find_map(|page| page["original"]["source"].as_str().map(str::to_owned))
}

/// The poster and the background of TVmaze's pictures of a show (`/shows/{id}/images`): the
/// main one of each kind, else the first. A background is wider than it is high.
pub(crate) fn pick_images(images: &Value) -> Images {
    let all = images.as_array().map(Vec::as_slice).unwrap_or_default();
    let pick = |kind: &str, wide: bool| {
        let fits = |image: &&Value| {
            let original = &image["resolutions"]["original"];
            let size = original["width"].as_u64().zip(original["height"].as_u64());
            image["type"] == kind && (!wide || size.is_none_or(|(w, h)| w > h))
        };
        let of_kind: Vec<&Value> = all.iter().filter(fits).collect();
        let image = of_kind.iter().find(|i| i["main"] == true).or(of_kind.first())?;
        image["resolutions"]["original"]["url"].as_str().map(str::to_owned)
    };
    Images { poster: pick("poster", false), background: pick("background", true) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let path = format!("{}/../../tests/fixtures/media_art/{name}.json", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap()
    }

    fn cleaned(query: &str, year: Option<u16>, episode: bool) -> Cleaned {
        Cleaned { query: query.into(), year, episode }
    }

    #[test]
    fn a_title_loses_its_episode_marker() {
        assert_eq!(clean("Tom and Jerry - Episode 12"), cleaned("Tom and Jerry", None, true));
        assert_eq!(clean("Tom and Jerry Ep 12"), cleaned("Tom and Jerry", None, true));
        assert_eq!(clean("Tom and Jerry Ep.12"), cleaned("Tom and Jerry", None, true));
        assert_eq!(clean("Tom and Jerry E12"), cleaned("Tom and Jerry", None, true));
        assert_eq!(clean("المحقق كونان الحلقة 5"), cleaned("المحقق كونان", None, true));
        assert_eq!(clean("المحقق كونان الحلقة ١٢"), cleaned("المحقق كونان", None, true));
    }

    #[test]
    fn a_number_before_a_colon_is_an_episode_s() {
        assert_eq!(clean("المحقق.كونان.29.:.الملاك"), cleaned("المحقق كونان", None, true), "dots part the words");
        assert_eq!(clean("Detective Conan 29: The Angel"), cleaned("Detective Conan", None, true));
        assert_eq!(clean("Detective Conan 29 | The Angel"), cleaned("Detective Conan", None, true));
        assert_eq!(clean("Apollo 13"), cleaned("Apollo 13", None, false), "a number at the end is the name's");
        assert_eq!(clean("Blade Runner 2049: Black Out"), cleaned("Blade Runner Black Out", Some(2049), false));
        assert_eq!(clean("Star Wars: Andor"), cleaned("Star Wars Andor", None, false), "a colon alone parts words");
        assert_eq!(clean("1917: The Making"), cleaned("1917 The Making", None, false));
    }

    #[test]
    fn a_title_loses_its_quality_and_source_tags() {
        assert_eq!(clean("Detective Conan S01E02 1080p"), cleaned("Detective Conan", None, true));
        assert_eq!(
            clean("[SubsPlease] One.Piece.E1071.720p.WEB-DL.x265.mkv"),
            cleaned("One Piece", None, true),
            "a bracket, dots for spaces, tags and the file's extension"
        );
        assert_eq!(clean("🔥 Breaking Bad 4K HEVC BluRay @movies_hd"), cleaned("Breaking Bad", None, false));
        assert_eq!(clean("Dune (2021) WEBRip x264.mp4"), cleaned("Dune", Some(2021), false));
    }

    #[test]
    fn a_title_loses_what_a_channel_adds_and_keeps_its_latin_part() {
        assert_eq!(clean("فيلم ثامبلينا"), cleaned("ثامبلينا", None, false));
        assert_eq!(clean("Cars 1 بدون ترجمة صوت انجليزي"), cleaned("Cars 1", None, false));
        assert_eq!(clean("Steps مدبلج فصحي"), cleaned("Steps", None, false));
        assert_eq!(clean("فيلم Hotel Transylvania 3 2018 مدبلج"), cleaned("Hotel Transylvania 3", Some(2018), false));
        assert_eq!(clean("مولان 1998"), cleaned("مولان", Some(1998), false), "one script: all of it");
        assert_eq!(clean("المحقق كونان HD"), cleaned("المحقق كونان", None, false), "a tag is no Latin part");
        assert_eq!(
            clean("الفار الطباخ Ratatouille مصري 2007"),
            cleaned("Ratatouille", Some(2007), false),
            "the smaller Latin part"
        );
        assert_eq!(clean("Tangled رابونزل انجليزية 2010"), cleaned("Tangled", Some(2010), false));
    }

    #[test]
    fn a_film_is_a_film_item_with_its_name_its_year_and_an_english_article() {
        let search = serde_json::json!({"query": {"search": [{"title": "Q1"}, {"title": "Q2"}, {"title": "Q3"}]}});
        let item = |name: &str, kind: &str, year: &str, article: Option<&str>| {
            let mut item = serde_json::json!({
                "labels": {"en": {"value": name}},
                "claims": {
                    "P31": [{"rank": "normal", "mainsnak": {"datavalue": {"value": {"id": kind}}}}],
                    "P577": [{"rank": "normal", "mainsnak": {"datavalue": {"value": {"time": year}}}}],
                },
            });
            if let Some(article) = article {
                item["sitelinks"] = serde_json::json!({"enwiki": {"title": article}});
            }
            item
        };
        let entities = serde_json::json!({"entities": {
            "Q1": item("Cars", "Q7889", "+2006-06-06T00:00:00Z", Some("Cars (video game)")),
            "Q2": item("Cars", "Q11424", "+2006-06-09T00:00:00Z", None),
            "Q3": item("Cars", "Q202866", "+2006-06-09T00:00:00Z", Some("Cars (film)")),
        }});
        let found = Film { id: "Q3".into(), article: "Cars (film)".into() };
        let pick =
            |query: &str, year: Option<u16>| pick_film(&search_ids(&search), &entities, &cleaned(query, year, false));
        assert_eq!(pick("Cars", None), Some(found.clone()), "a film, with an article");
        assert_eq!(pick("Cars", Some(2006)), Some(found));
        assert_eq!(pick("Cars", Some(2017)), None, "another year");
        assert_eq!(pick("Car", None), None, "a name like it is not enough");

        let arabic = serde_json::json!({"entities": {"Q3": {
            "labels": {"en": {"value": "Mulan"}, "ar": {"value": "مولان"}},
            "aliases": {"ar": [{"value": "مولان الأسطورة"}]},
            "claims": {
                "P31": [{"rank": "normal", "mainsnak": {"datavalue": {"value": {"id": "Q202866"}}}}],
                "P577": [{"rank": "normal", "mainsnak": {"datavalue": {"value": {"time": "+1998-06-19T00:00:00Z"}}}}],
            },
            "sitelinks": {"enwiki": {"title": "Mulan (1998 film)"}},
        }}});
        let mulan = Some(Film { id: "Q3".into(), article: "Mulan (1998 film)".into() });
        assert_eq!(
            pick_film(&search_ids(&search), &arabic, &cleaned("مولان", Some(1998), false)),
            mulan,
            "its Arabic label"
        );
        let sequel = serde_json::json!({"entities": {"Q3": {
            "labels": {"en": {"value": "Hotel Transylvania 3: Summer Vacation"}},
            "claims": {"P31": [{"rank": "normal", "mainsnak": {"datavalue": {"value": {"id": "Q202866"}}}}]},
            "sitelinks": {"enwiki": {"title": "Hotel Transylvania 3: Summer Vacation"}},
        }}});
        assert!(
            pick_film(&search_ids(&search), &sequel, &cleaned("Hotel Transylvania 3", None, false)).is_some(),
            "before a colon"
        );

        let film = |name: &str, year: &str| item(name, "Q202866", year, Some(name));
        let mut three = film("Despicable Me 3", "+2017-06-30T00:00:00Z");
        three["aliases"] = serde_json::json!({"en": [{"value": "Despicable Me Three"}]});
        let three = serde_json::json!({"entities": {"Q1": three}});
        let wrong_year = cleaned("Despicable Me", Some(2017), false);
        assert_eq!(pick_film(&search_ids(&search), &three, &wrong_year), None, "another number is another film");
        let mut the_brave = film("The Brave", "+1997-05-10T00:00:00Z");
        the_brave["aliases"] = serde_json::json!({"en": [{"value": "Brave"}]});
        let brave = serde_json::json!({"entities": {
            "Q1": the_brave,
            "Q2": film("Brave", "+2012-06-22T00:00:00Z"),
        }});
        let picked = pick_film(&search_ids(&search), &brave, &cleaned("Brave", None, false)).map(|f| f.id);
        assert_eq!(picked.as_deref(), Some("Q2"), "the name as it is, before one with The");
        let beasts = serde_json::json!({"entities": {
            "Q1": film("The Sea Beast", "+1926-01-15T00:00:00Z"),
            "Q2": film("The Sea Beast", "+2022-07-08T00:00:00Z"),
        }});
        assert_eq!(
            pick_film(&search_ids(&search), &beasts, &cleaned("Sea Beast", None, false)),
            None,
            "two of the name, no year"
        );
        let picked = pick_film(&search_ids(&search), &beasts, &cleaned("Sea Beast", Some(2022), false)).map(|f| f.id);
        assert_eq!(picked.as_deref(), Some("Q2"), "the year tells them apart");

        let oliver = serde_json::json!({"entities": {"Q1": {
            "labels": {"ar": {"value": "أوليفر وشركاه"}},
            "claims": {"P31": [{"rank": "normal", "mainsnak": {"datavalue": {"value": {"id": "Q202866"}}}}]},
            "sitelinks": {"enwiki": {"title": "Oliver & Company"}},
        }}});
        let picked = pick_film(&search_ids(&search), &oliver, &cleaned("اوليفر وشركاه", None, false)).map(|f| f.id);
        assert_eq!(picked.as_deref(), Some("Q1"), "an Arabic name of another spelling");
        assert_eq!(film_name("Cars 1"), "Cars");
        let answer = serde_json::json!({"query": {"pages": {
            "7": {"index": 2, "title": "أوليفر تويست", "pageprops": {"wikibase_item": "Q164974"}},
            "9": {"index": 1, "title": "أوليفر وشركاه", "pageprops": {"wikibase_item": "Q216929"}},
            "4": {"index": 3, "title": "صفحة"},
        }}});
        assert_eq!(article_ids(&answer), ["Q216929", "Q164974"], "in the search's order");
        assert_eq!(film_name("Apollo 13"), "Apollo 13");
        assert_eq!(film_name("1"), "1");
    }

    #[test]
    fn a_page_s_image_is_its_original() {
        let answer = serde_json::json!({"query": {"pages": {"920613": {
            "title": "Cars (film)",
            "original": {"source": "https://upload.wikimedia.org/wikipedia/en/3/34/Cars_2006.jpg", "width": 259},
        }}}});
        assert_eq!(
            page_image(&answer).as_deref(),
            Some("https://upload.wikimedia.org/wikipedia/en/3/34/Cars_2006.jpg")
        );
        assert_eq!(page_image(&serde_json::json!({"query": {"pages": {"1": {"title": "X"}}}})), None);
    }

    #[test]
    fn a_year_is_a_filter_not_part_of_the_query() {
        assert_eq!(clean("The Lion King 1994"), cleaned("The Lion King", Some(1994), false));
        assert_eq!(clean("1917"), cleaned("1917", None, false), "a title that is a year keeps it");
        assert_eq!(clean("2001 A Space Odyssey 1968"), cleaned("2001 A Space Odyssey", Some(1968), false));
    }

    #[test]
    fn arabic_letters_say_the_title_is_arabic() {
        assert!(is_arabic("المحقق كونان"));
        assert!(!is_arabic("Detective Conan"));
    }

    #[test]
    fn names_that_differ_in_case_and_signs_are_the_same() {
        assert!((similarity("Tom & Jerry", "tom and jerry") - 1.0).abs() < 1e-9);
        assert!(similarity("The Lion King", "Lao Gong Qing He Wo Lian Ai Ba") < 0.3);
    }

    #[test]
    fn an_episode_finds_its_show() {
        let show = pick_show(&fixture("search-tom-and-jerry"), &clean("Tom and Jerry - Episode 12"), true).unwrap();
        assert_eq!((show.id, show.name.as_str()), (72278, "Tom and Jerry"));
        let show = pick_show(&fixture("search-detective-conan"), &clean("Detective Conan S01E02 1080p"), true).unwrap();
        assert_eq!(show.id, 5429);
        assert_eq!(show.premiered, Some(1996));
        assert!(show.poster.unwrap().ends_with("/1616242.jpg"));
    }

    #[test]
    fn a_weak_match_is_no_match() {
        let search = fixture("search-the-lion-king");
        assert_eq!(pick_show(&search, &clean("The Lion King 1994"), false), None, "not the Chinese drama");
        assert_eq!(pick_show(&search, &clean("The Lion King"), true), None, "not as a series either");
    }

    #[test]
    fn the_year_must_match_when_the_title_has_one() {
        let search = fixture("search-detective-conan");
        assert_eq!(pick_show(&search, &cleaned("Detective Conan", Some(1990), true), true), None);
        assert!(pick_show(&search, &cleaned("Detective Conan", Some(2004), true), true).is_some(), "it still runs");
    }

    #[test]
    fn a_film_with_no_show_finds_nothing() {
        let search = fixture("search-the-shawshank-redemption");
        assert_eq!(pick_show(&search, &clean("The Shawshank Redemption 1994 1080p"), false), None);
    }

    #[test]
    fn a_title_alone_must_be_the_show_s_name() {
        let search = fixture("search-tom-and-jerry");
        assert!(pick_show(&search, &clean("Tom and Jerry"), false).is_some());
        assert_eq!(pick_show(&search, &clean("Tom and Jerry Tale"), false), None, "near is not enough");
        assert!(pick_show(&search, &clean("Tom and Jerry Tale - Episode 1"), true).is_some(), "for an episode it is");
    }

    #[test]
    fn an_arabic_title_finds_the_series_not_the_manga() {
        let search = fixture("wikidata-search-conan");
        let ids = wikidata_ids(&search);
        assert_eq!(ids.first().map(String::as_str), Some("Q185143"));
        let pick = pick_wikidata(&search, &fixture("wikidata-entities-conan"), &clean("المحقق كونان الحلقة 5"));
        assert_eq!(pick, Some(WikiPick::TvMaze(5429)));
    }

    #[test]
    fn an_arabic_title_with_no_series_finds_nothing() {
        let mut search = fixture("wikidata-search-conan");
        search["search"].as_array_mut().unwrap().retain(|hit| hit["id"] != "Q5363072");
        let pick = pick_wikidata(&search, &fixture("wikidata-entities-conan"), &clean("المحقق كونان"));
        assert_eq!(pick, None, "a franchise, a manga and films only");
    }

    #[test]
    fn an_item_with_only_an_imdb_id_finds_the_show_by_it() {
        let search = fixture("wikidata-search-conan");
        let mut entities = fixture("wikidata-entities-conan");
        entities["entities"]["Q5363072"]["claims"].as_object_mut().unwrap().remove("P8600");
        let pick = pick_wikidata(&search, &entities, &clean("المحقق كونان"));
        assert_eq!(pick, Some(WikiPick::Imdb("tt0131179".into())));
    }

    #[test]
    fn a_show_s_pictures_are_its_main_poster_and_a_wide_background() {
        let images = pick_images(&fixture("images-5429"));
        assert!(images.poster.unwrap().ends_with("/1616242.jpg"));
        assert!(images.background.unwrap().ends_with("/556839.jpg"));
    }

    #[test]
    fn a_show_reads_from_its_own_answer() {
        let show = read_show(&fixture("show-5429")).unwrap();
        assert_eq!((show.id, show.premiered, show.ended), (5429, Some(1996), None));
    }
}
