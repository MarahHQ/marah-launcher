//! A video's poster: a photo its channel posted with it. Many channels post a film's poster
//! with the film, in the same album, or as a photo post just before it. The card then shows
//! the poster in place of the video's first frame, which is often black.
//!
//! A video's poster is, in this order: the first photo of its album; else the photo of the
//! post before it, when that post is a photo with no video, by the same author, at most
//! [`WINDOW`] seconds before, with no video between. Posts of text only may be between. A
//! photo of an album that holds a video is that video's, not another's.

use std::collections::BTreeMap;

use crate::page::Post;

/// The longest time between a photo post and the video it is the poster of, in seconds. A film
/// often goes up well after its poster: a large file takes a while to send.
pub const WINDOW: i64 = 3 * 60 * 60;

/// The poster of each video of `posts` that has one: the video's post number, and the photo's.
/// `posts` may come in any order, from several pages.
pub fn posters(posts: &[Post]) -> BTreeMap<u64, u64> {
    let mut sorted: Vec<&Post> = posts.iter().collect();
    sorted.sort_by_key(|p| p.number);
    sorted.dedup_by_key(|p| p.number);
    let mut found = BTreeMap::new();
    for (at, post) in sorted.iter().enumerate() {
        let photo = post.album.and_then(|album| album_photo(&sorted, album)).or_else(|| photo_before(&sorted, at));
        if let Some(photo) = photo {
            for video in &post.videos {
                found.insert(video.number, photo);
            }
        }
    }
    found
}

/// The first photo of the album `album`, when one of its posts is a photo with no video.
fn album_photo(sorted: &[&Post], album: i64) -> Option<u64> {
    sorted.iter().filter(|p| p.album == Some(album) && p.videos.is_empty()).flat_map(|p| &p.photos).copied().min()
}

/// The photo posted just before the post at `at`, by the rule of the module.
fn photo_before(sorted: &[&Post], at: usize) -> Option<u64> {
    let post = sorted[at];
    let when = seconds(&post.posted)?;
    for before in sorted[..at].iter().rev() {
        if !before.videos.is_empty() {
            return None;
        }
        if when - seconds(&before.posted)? > WINDOW {
            return None;
        }
        if before.photos.is_empty() {
            continue;
        }
        if before.author != post.author {
            return None;
        }
        return match before.album {
            // A photo of an album with a video is that video's.
            Some(album) if sorted.iter().any(|p| p.album == Some(album) && !p.videos.is_empty()) => None,
            Some(album) => album_photo(sorted, album),
            None => before.photos.first().copied(),
        };
    }
    None
}

/// The seconds since 1970 of an RFC 3339 time, such as `2026-05-14T16:08:31+00:00` or
/// `2026-05-14T16:08:31Z`. `None` when it doesn't read.
pub fn seconds(time: &str) -> Option<i64> {
    let number = |from: usize, to: usize| time.get(from..to)?.parse::<i64>().ok();
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let rest = time.get(19..)?;
    let zone = rest.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match zone.as_bytes().first() {
        Some(b'Z') | Some(b'z') => 0,
        Some(sign @ (b'+' | b'-')) => {
            let hours: i64 = zone.get(1..3)?.parse().ok()?;
            let minutes: i64 = zone.get(4..6)?.parse().ok()?;
            let offset = hours * 3600 + minutes * 60;
            if *sign == b'-' { -offset } else { offset }
        }
        _ => return None,
    };
    // Days from 1970-01-01, by the civil calendar.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let of_era = y - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let of_era_days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    let days = era * 146_097 + of_era_days - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::PostVideo;

    /// A post at `minute` past noon: a video when `video`, a photo when `photo`.
    fn post(number: u64, minute: u32, video: bool, photo: bool) -> Post {
        Post {
            channel: "films".into(),
            number,
            posted: format!("2026-03-01T12:{minute:02}:00+00:00"),
            videos: if video { vec![PostVideo { number, ..PostVideo::default() }] } else { Vec::new() },
            photos: if photo { vec![number] } else { Vec::new() },
            ..Post::default()
        }
    }

    fn in_album(post: Post, album: i64) -> Post {
        Post { album: Some(album), ..post }
    }

    #[test]
    fn times_read_as_seconds() {
        assert_eq!(seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(seconds("2026-05-14T16:08:31+00:00"), Some(1_778_774_911));
        assert_eq!(seconds("2026-05-14T18:08:31+02:00"), Some(1_778_774_911));
        assert_eq!(seconds("2000-02-29T00:00:00.5Z"), Some(951_782_400));
        assert_eq!(seconds("yesterday"), None);
    }

    #[test]
    fn a_photo_in_the_video_s_album_is_its_poster() {
        let posts =
            [in_album(post(10, 0, false, true), 7), in_album(post(11, 0, true, false), 7), post(12, 0, true, false)];
        assert_eq!(posters(&posts), BTreeMap::from([(11, 10)]));
        // The photo comes after the video in the album, and on another page.
        let posts =
            [in_album(post(21, 0, false, true), 8), post(5, 0, false, false), in_album(post(20, 0, true, false), 8)];
        assert_eq!(posters(&posts), BTreeMap::from([(20, 21)]));
    }

    #[test]
    fn the_photo_post_just_before_a_video_is_its_poster() {
        let posts = [post(1, 0, false, true), post(2, 4, true, false)];
        assert_eq!(posters(&posts), BTreeMap::from([(2, 1)]));
        let text_between = [post(1, 0, false, true), post(2, 1, false, false), post(3, 2, true, false)];
        assert_eq!(posters(&text_between), BTreeMap::from([(3, 1)]), "a text post between");
    }

    #[test]
    fn a_photo_too_long_before_by_another_author_or_past_a_video_is_not_a_poster() {
        let late = Post { posted: "2026-03-01T15:01:00+00:00".into(), ..post(2, 0, true, false) };
        assert!(posters(&[post(1, 0, false, true), late]).is_empty(), "three hours and a minute");
        let slow = Post { posted: "2026-03-01T14:30:00+00:00".into(), ..post(2, 0, true, false) };
        assert_eq!(
            posters(&[post(1, 0, false, true), slow]),
            BTreeMap::from([(2, 1)]),
            "two and a half hours: a slow upload"
        );
        let video_between = [post(1, 0, false, true), post(2, 1, true, false), post(3, 2, true, false)];
        assert_eq!(posters(&video_between), BTreeMap::from([(2, 1)]), "only the first video gets it");
        let signed = Post { author: Some("Sara".into()), ..post(1, 0, false, true) };
        let other = Post { author: Some("Omar".into()), ..post(2, 1, true, false) };
        assert!(posters(&[signed, other]).is_empty(), "another author");
        let album =
            [in_album(post(1, 0, false, true), 4), in_album(post(2, 0, true, false), 4), post(3, 1, true, false)];
        assert_eq!(posters(&album), BTreeMap::from([(2, 1)]), "the album's photo is its own video's");
    }

    #[test]
    fn a_photo_album_before_a_video_gives_its_first_photo() {
        let posts =
            [in_album(post(1, 0, false, true), 3), in_album(post(2, 0, false, true), 3), post(3, 1, true, false)];
        assert_eq!(posters(&posts), BTreeMap::from([(3, 1)]));
    }
}
