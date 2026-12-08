//! Reads Telegram's public web pages: a channel's preview (`https://t.me/s/<channel>`), and one
//! post's page (`https://t.me/<channel>/<post>?embed=1&mode=tme`). Plain text search over the
//! HTML, by the class names Telegram's pages use: no parser, and a page that changes shape reads
//! as fewer posts, never as an error.

/// The channel preview's address, at its newest posts or at the posts before `before`.
pub fn channel_url(channel: &str, before: Option<u64>) -> String {
    match before {
        Some(before) => format!("https://t.me/s/{channel}?before={before}"),
        None => format!("https://t.me/s/{channel}"),
    }
}

/// One post's own page, which names its video's file.
pub fn post_url(channel: &str, post: u64) -> String {
    format!("https://t.me/{channel}/{post}?embed=1&mode=tme")
}

/// A post's link, as Telegram shares it: `t.me/c/<id>/<post>` in a private channel.
pub fn post_link(channel: &str, post: u64) -> String {
    match channel.strip_prefix("-100") {
        Some(id) => format!("https://t.me/c/{id}/{post}"),
        None => format!("https://t.me/{channel}/{post}"),
    }
}

/// Whether `key` is a private channel's: `-100<id>`, its id as Telegram's bots write it, or
/// `+<hash>`, the hash of an invite link to it. Only the account reads those: Telegram has no
/// web page for them. Neither can be a public channel's name, which starts with a letter.
pub fn is_private(key: &str) -> bool {
    key.starts_with('-') || key.starts_with('+')
}

/// The key of the private channel whose id is `id`, as `t.me/c/<id>` gives it.
fn id_key(id: &str, typed: &str) -> Result<String, String> {
    match id.parse::<u64>() {
        Ok(id) if id > 0 => Ok(format!("-100{id}")),
        _ => Err(format!("\"{typed}\" isn't a link to a private channel, such as t.me/c/1234567890")),
    }
}

/// The key of the private channel an invite link's `hash` opens. Its case stays: the hash is
/// read as written.
fn invite_key(hash: &str, typed: &str) -> Result<String, String> {
    let valid =
        (8..=64).contains(&hash.len()) && hash.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !valid {
        return Err(format!("\"{typed}\" isn't an invite link, such as t.me/+AbCdEfGh123"));
    }
    Ok(format!("+{hash}"))
}

/// A page as read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    /// The channel's title. Empty when the page doesn't show it.
    pub title: String,
    pub picture: Option<String>,
    /// The page of older posts: the number to ask `before=` with. `None` at the channel's start,
    /// and on a post's own page.
    pub before: Option<u64>,
    /// The posts, oldest first, as the page lists them.
    pub posts: Vec<Post>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Post {
    pub channel: String,
    pub number: u64,
    /// The post's text, as plain text with its line breaks.
    pub text: String,
    /// RFC 3339.
    pub posted: String,
    /// The posts its text links to: `t.me/<channel>/<post>`, in order, each once.
    pub links: Vec<(String, u64)>,
    /// The public channels its text links to or names, by name, in order, each once: a link to
    /// the channel or to one of its posts, or `@name`. Bots and private links are left out.
    pub channels: Vec<String>,
    pub videos: Vec<PostVideo>,
    /// The photos it shows, by their posts' numbers: through the account, the post itself
    /// when it is a photo. The web page gives none.
    pub photos: Vec<u64>,
    /// The album it is part of: the posts of one album share it. Through the account only.
    pub album: Option<i64>,
    /// The name its author signed it with, in a channel that signs its posts.
    pub author: Option<String>,
}

/// A video in a post. A post of several (an album) has one for each, each with its own number.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PostVideo {
    pub number: u64,
    pub thumbnail: Option<String>,
    /// The file, when the page names it. Its address works for a while only.
    pub file: Option<String>,
    pub seconds: Option<u64>,
    /// The file's size in bytes, and the picture's width and height: only through the account,
    /// the web page shows none of them.
    pub size: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Read through the player's Telegram account: it downloads through the account.
    pub in_account: bool,
    /// It has a thumbnail that the account hands out: [`crate::account::Account::thumbnail`].
    pub thumbnail_in_account: bool,
}

/// Reads a channel's preview page or a post's page.
pub fn parse(html: &str) -> Page {
    let title = between(html, "tgme_channel_info_header_title\"><span dir=\"auto\">", "</span>")
        .or_else(|| {
            between(html, "tgme_widget_message_owner_name\"", "</span>").map(|s| after(s, "<span dir=\"auto\">"))
        })
        .map(|t| text(t).trim().to_owned())
        .unwrap_or_default();
    let picture = between(html, "<i class=\"tgme_page_photo_image", "</i>")
        .and_then(|s| between(s, "<img src=\"", "\""))
        .map(unescape);
    let before = between(html, "<link rel=\"prev\" href=\"", "\"").and_then(|href| {
        let (_, number) = href.split_once("before=")?;
        number.parse().ok()
    });
    let mut posts = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find("data-post=\"") {
        let body = &rest[start + "data-post=\"".len()..];
        let end = body.find("data-post=\"").unwrap_or(body.len());
        if let Some(post) = post(&body[..end]) {
            posts.push(post);
        }
        rest = &body[end..];
    }
    Page { title, picture, before, posts }
}

/// One post, from its `data-post` value to the next post's.
fn post(segment: &str) -> Option<Post> {
    let id = &segment[..segment.find('"')?];
    let (channel, number) = id.split_once('/')?;
    let number: u64 = number.parse().ok()?;
    let message =
        between(segment, "class=\"tgme_widget_message_text", "</div>").map(|s| after(s, ">")).unwrap_or_default();
    let posted = between(segment, "class=\"tgme_widget_message_date\"", "</time>")
        .and_then(|s| between(s, "datetime=\"", "\""))
        .unwrap_or_default()
        .to_owned();
    let mut links: Vec<(String, u64)> = Vec::new();
    let mut channels: Vec<String> = Vec::new();
    // A link may be hidden behind words: its address is the anchor's, not the text's.
    for href in all_between(message, "href=\"", "\"") {
        let href = unescape(href);
        if let Some(link) = post_of_link(&href)
            && !links.contains(&link)
        {
            links.push(link);
        }
        add_channel(&mut channels, linked_channel(&href));
    }
    let mut videos = Vec::new();
    let mut players = segment;
    while let Some(start) = players.find("tgme_widget_message_video_player") {
        let body = &players[start + 1..];
        let end = body.find("tgme_widget_message_video_player").unwrap_or(body.len());
        let player = &body[..end];
        let own = between(player, "href=\"", "\"").and_then(|href| post_of_link(&unescape(href)));
        videos.push(PostVideo {
            number: own.map_or(number, |(_, n)| n),
            thumbnail: between(player, "background-image:url('", "')").map(unescape),
            file: between(player, "<video src=\"", "\"").map(unescape).filter(|f| f.starts_with("https://")),
            seconds: between(player, "message_video_duration", "</time>").map(|s| after(s, ">")).and_then(seconds),
            ..PostVideo::default()
        });
        players = &body[end..];
    }
    let text = text(message).trim().to_owned();
    for name in channels_in_text(&text) {
        add_channel(&mut channels, Some(name));
    }
    Some(Post { channel: channel.to_owned(), number, text, posted, links, channels, videos, ..Post::default() })
}

/// The posts a post's plain text links to, `t.me/<channel>/<post>`, in order, each once.
pub fn links_in_text(text: &str) -> Vec<(String, u64)> {
    let mut links: Vec<(String, u64)> = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || "()<>[]\"'«»".contains(c)) {
        let word = word.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        let link = if word.starts_with("t.me/") { format!("https://{word}") } else { word.to_owned() };
        if let Some(post) = post_of_link(&link)
            && !links.contains(&post)
        {
            links.push(post);
        }
    }
    links
}

/// The public channels a post's plain text links to or names, `t.me/<channel>`, a link to one
/// of its posts, or `@channel`, in order, each once.
pub fn channels_in_text(text: &str) -> Vec<String> {
    let mut channels: Vec<String> = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || "()<>[]\"'«»".contains(c)) {
        let word = word.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        let found = match word.strip_prefix('@') {
            Some(_) => channel_name(word).ok().filter(|name| !is_bot(name)),
            None => linked_channel(word),
        };
        add_channel(&mut channels, found);
    }
    channels
}

/// Adds `found` to `channels`, once.
pub fn add_channel(channels: &mut Vec<String>, found: Option<String>) {
    if let Some(name) = found
        && !channels.contains(&name)
    {
        channels.push(name);
    }
}

/// The public channel a link goes to: `t.me/<channel>`, `t.me/s/<channel>` or a link to one of
/// its posts, with or without `https://`. Not a private link (`t.me/+…`, `/joinchat/`, `/c/`),
/// one of Telegram's own pages (`t.me/share`, `t.me/addstickers` and such), nor a bot.
pub fn linked_channel(href: &str) -> Option<String> {
    let path = ["https://", "http://"].iter().find_map(|scheme| href.strip_prefix(scheme)).unwrap_or(href);
    let path = ["t.me/", "telegram.me/", "www.t.me/"].iter().find_map(|host| path.strip_prefix(host))?;
    let first = path.split(['/', '?', '#']).next().unwrap_or("");
    if TELEGRAM_PAGES.contains(&first.to_ascii_lowercase().as_str()) {
        return None;
    }
    channel_name(href).ok().filter(|name| !is_bot(name) && !is_private(name))
}

/// The first parts of `t.me` links that are Telegram's own pages, not a channel.
const TELEGRAM_PAGES: &[&str] = &[
    "share",
    "addstickers",
    "addemoji",
    "addlist",
    "addtheme",
    "proxy",
    "socks",
    "iv",
    "boost",
    "login",
    "setlanguage",
    "invoice",
    "giftcode",
    "contact",
    "confirmphone",
    "bg",
];

/// A bot's name ends in "bot": a bot posts no channel of videos.
fn is_bot(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with("bot")
}

/// The post a link names: `https://t.me/<channel>/<post>`, with or without `?single` and such.
/// Not a private channel's (`/c/`), nor the preview's (`/s/`).
pub fn post_of_link(href: &str) -> Option<(String, u64)> {
    let path = href.strip_prefix("https://t.me/").or_else(|| href.strip_prefix("http://t.me/"))?;
    let path = path.split(['?', '#']).next()?;
    let mut parts = path.split('/');
    let (channel, number) = (parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let channel = channel_name(channel).ok().filter(|name| !is_private(name))?;
    Some((channel, number.parse().ok()?))
}

/// A channel's key from what the player typed: a public channel's `name`, `@name`,
/// `t.me/name`, `https://t.me/s/name` or a link to one of its posts; or a private channel's
/// invite link (`t.me/+…`, `t.me/joinchat/…`), link (`t.me/c/<id>`, or one of its posts) or id
/// (`-100<id>`): see [`is_private`]. `Err` with words for the player.
/// A channel as the player typed it: the channel, then any name of their own for it, as in
/// `@name My name`. The name, when given, is the channel's title in the launcher.
pub fn channel_entry(typed: &str) -> Result<(String, Option<String>), String> {
    let typed = typed.trim();
    let (channel, given) = typed.split_once(char::is_whitespace).unwrap_or((typed, ""));
    let given = given.split_whitespace().collect::<Vec<_>>().join(" ");
    Ok((channel_name(channel)?, Some(given).filter(|g| !g.is_empty())))
}

pub fn channel_name(typed: &str) -> Result<String, String> {
    let typed = typed.trim();
    let path = ["https://", "http://"].iter().find_map(|scheme| typed.strip_prefix(scheme)).unwrap_or(typed);
    let path = ["t.me/", "telegram.me/", "www.t.me/"].iter().find_map(|host| path.strip_prefix(host));
    let name = match path {
        Some(path) => {
            let mut parts = path.split(['?', '#']).next().unwrap_or("").split('/').filter(|p| !p.is_empty());
            let first = parts.next().unwrap_or("");
            if let Some(hash) = first.strip_prefix('+') {
                return invite_key(hash, typed);
            }
            match first {
                "joinchat" => return invite_key(parts.next().unwrap_or(""), typed),
                "c" => return id_key(parts.next().unwrap_or(""), typed),
                "s" => parts.next().unwrap_or(""),
                _ => first,
            }
        }
        None => match typed.strip_prefix("-100") {
            Some(id) => return id_key(id, typed),
            None => typed.strip_prefix('@').unwrap_or(typed),
        },
    };
    let valid = (4..=32).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid {
        return Err(format!(
            "\"{typed}\" isn't a channel's name or link, such as @name, t.me/name or t.me/+AbCdEfGh123"
        ));
    }
    // Telegram's names are the same in any case: one form, so a channel is never listed twice.
    Ok(name.to_ascii_lowercase())
}

/// `0:06`, `12:34` or `1:02:03`, in seconds.
fn seconds(time: &str) -> Option<u64> {
    let mut total = 0u64;
    for part in time.trim().split(':') {
        total = total.checked_mul(60)?.checked_add(part.parse().ok()?)?;
    }
    Some(total)
}

/// HTML as plain text: `<br/>` as a line break, no tags, the entities read.
fn text(html: &str) -> String {
    let html = html.replace("<br/>", "\n").replace("<br>", "\n");
    let mut out = String::with_capacity(html.len());
    let mut rest = html.as_str();
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        rest = rest[start..].find('>').map_or("", |end| &rest[start + end + 1..]);
    }
    out.push_str(rest);
    unescape(&out)
}

/// Reads the HTML entities Telegram's pages use.
fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let Some(end) = tail.find(';').filter(|&e| e <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let name = &tail[1..end];
        let read = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => name
                .strip_prefix("#x")
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| name.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                .and_then(char::from_u32),
        };
        match read {
            Some(c) => {
                out.push(c);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// What is between the first `start` and the next `end` after it.
fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let from = s.find(start)? + start.len();
    let to = s[from..].find(end)?;
    Some(&s[from..from + to])
}

/// Each piece between `start` and the next `end`.
fn all_between<'a>(mut s: &'a str, start: &'a str, end: &'a str) -> impl Iterator<Item = &'a str> {
    std::iter::from_fn(move || {
        let from = s.find(start)? + start.len();
        let to = s[from..].find(end)?;
        let found = &s[from..from + to];
        s = &s[from + to..];
        Some(found)
    })
}

/// What follows the first `mark`, or all of `s` without one.
fn after<'a>(s: &'a str, mark: &str) -> &'a str {
    s.find(mark).map_or(s, |i| &s[i + mark.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_post_s_text_links_are_found_each_once() {
        let text = "Watch (t.me/durov/12), and https://t.me/telegram/7. Again: t.me/durov/12! \
                    Not t.me/s/durov/3 nor t.me/c/123/4 nor https://example.com/x/1";
        assert_eq!(links_in_text(text), [("durov".to_owned(), 12), ("telegram".to_owned(), 7)]);
    }

    const PAGE: &str = include_str!("../fixtures/channel-page.html");
    const BEFORE: &str = include_str!("../fixtures/channel-page-before.html");
    const POST: &str = include_str!("../fixtures/post-embed.html");
    const NO_VIDEO: &str = include_str!("../fixtures/post-embed-no-video.html");

    #[test]
    fn a_channel_page_gives_its_title_picture_posts_and_the_page_before() {
        let page = parse(PAGE);
        assert_eq!(page.title, "Telegram News");
        assert!(page.picture.as_deref().is_some_and(|p| p.starts_with("https://cdn1.telesco.pe/file/")));
        assert_eq!(page.before, Some(441));
        let numbers: Vec<u64> = page.posts.iter().map(|p| p.number).collect();
        assert_eq!(numbers, [441, 442, 459, 460]);
        assert!(page.posts.iter().all(|p| p.channel == "telegram"));
    }

    #[test]
    fn a_video_post_gives_its_file_thumbnail_length_text_and_date() {
        let page = parse(PAGE);
        let post = &page.posts[0];
        assert_eq!(post.posted, "2026-05-14T16:08:31+00:00");
        assert!(
            post.text.starts_with("Bot-to-Bot Communication. Bots are now able to respond to other bots"),
            "{}",
            post.text
        );
        assert!(post.text.contains("\n\nAI enthusiasts"), "line breaks stay: {}", post.text);
        let [video] = post.videos.as_slice() else { panic!("one video: {:?}", post.videos) };
        assert_eq!(video.number, 441);
        assert_eq!(video.seconds, Some(6));
        assert!(video.thumbnail.as_deref().is_some_and(|t| t.starts_with("https://cdn1.telesco.pe/file/")));
        let file = video.file.as_deref().unwrap();
        assert!(file.starts_with("https://cdn1.telesco.pe/file/c01503a63e.mp4?token="), "{file}");
    }

    #[test]
    fn a_post_without_a_video_has_none() {
        let page = parse(PAGE);
        assert!(page.posts[3].videos.is_empty());
        assert!(parse(NO_VIDEO).posts[0].videos.is_empty());
    }

    #[test]
    fn a_post_s_links_to_other_posts_are_listed_once_each() {
        let page = parse(BEFORE);
        let post = page.posts.iter().find(|p| p.number == 421).unwrap();
        assert!(post.links.contains(&("durov".into(), 462)), "{:?}", post.links);
        assert!(post.links.contains(&("telegram".into(), 422)));
        let unique: std::collections::BTreeSet<_> = post.links.iter().collect();
        assert_eq!(unique.len(), post.links.len());
    }

    #[test]
    fn the_oldest_page_says_where_the_page_before_it_starts() {
        assert_eq!(parse(BEFORE).before, Some(420));
    }

    #[test]
    fn a_post_s_own_page_gives_the_channel_s_title_and_its_video_s_file() {
        let page = parse(POST);
        assert_eq!(page.title, "Telegram News");
        assert_eq!(page.before, None);
        let [post] = page.posts.as_slice() else { panic!("one post") };
        assert_eq!((post.channel.as_str(), post.number), ("telegram", 441));
        assert!(post.videos[0].file.as_deref().is_some_and(|f| f.contains(".mp4?token=")));
    }

    #[test]
    fn a_channel_reads_from_a_name_or_a_link() {
        for typed in ["telegram", "@telegram", "t.me/telegram", "https://t.me/s/telegram", "https://t.me/Telegram/441"]
        {
            assert_eq!(channel_name(typed).as_deref(), Ok("telegram"), "{typed}");
        }
    }

    #[test]
    fn a_private_link_gives_its_key_and_a_bad_name_is_refused() {
        // A private channel: an invite link keeps its case, a link to it gives its id.
        for (typed, key) in [
            ("https://t.me/+AbCdEfGh123", "+AbCdEfGh123"),
            ("t.me/joinchat/AbCd_Ef-12", "+AbCd_Ef-12"),
            ("https://t.me/c/1234567890/4", "-1001234567890"),
            ("t.me/c/1234567890", "-1001234567890"),
            ("-1001234567890", "-1001234567890"),
        ] {
            assert_eq!(channel_name(typed).as_deref(), Ok(key), "{typed}");
            assert!(is_private(key), "{key}");
        }
        for typed in ["https://t.me/+short", "t.me/joinchat/", "https://t.me/c/abc/4", "t.me/c/0", "-100x"] {
            assert!(channel_name(typed).is_err(), "{typed}");
        }
        assert!(!is_private("telegram"));
        assert_eq!(post_link("-1001234567890", 7), "https://t.me/c/1234567890/7");
        assert_eq!(post_link("telegram", 7), "https://t.me/telegram/7");
        // Links in a post to a private channel are not followed: they are another's to open.
        assert_eq!(linked_channel("https://t.me/+AbCdEfGh123"), None);
        assert_eq!(linked_channel("https://t.me/c/1234567890/4"), None);
        for typed in ["", "ab", "1abc", "bad name", "t.me/"] {
            assert!(channel_name(typed).is_err(), "{typed}");
        }
    }

    #[test]
    fn a_link_names_a_public_post_only() {
        assert_eq!(post_of_link("https://t.me/durov/462"), Some(("durov".into(), 462)));
        assert_eq!(post_of_link("https://t.me/telegram/441?single"), Some(("telegram".into(), 441)));
        assert_eq!(post_of_link("https://t.me/c/123/4"), None);
        assert_eq!(post_of_link("https://t.me/s/telegram"), None);
        assert_eq!(post_of_link("https://example.com/a/1"), None);
    }

    #[test]
    fn lengths_and_entities_read() {
        assert_eq!(seconds("0:06"), Some(6));
        assert_eq!(seconds("1:02:03"), Some(3723));
        assert_eq!(seconds("x"), None);
        assert_eq!(unescape("a&amp;b&nbsp;c&#39;d&#x41;&bogus"), "a&b c'dA&bogus");
    }
}
