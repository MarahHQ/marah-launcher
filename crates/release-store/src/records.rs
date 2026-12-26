//! The store's own records of the API's types. postcard writes no field names, and it can't
//! read the API's `ImageSource`, which is tagged for the plugins' JSON. So the store keeps
//! these plain copies. Each conversion takes the API type apart field by field: a field the
//! API adds fails the build here until the record has it too.

use launcher_api::{Fact, GameMetadata, HostPath, ImageSource, Rating, RelPath, Release};
use launcher_core::{HeadArt, ReleaseHead};
use serde::{Deserialize, Serialize};

/// The records' format. Change it with any record type: the store then fills itself again.
pub const FORMAT: u32 = 1;

#[derive(Serialize, Deserialize)]
enum Image {
    Url(String),
    Asset(RelPath),
    Folder(HostPath),
}

impl From<ImageSource> for Image {
    fn from(image: ImageSource) -> Self {
        match image {
            ImageSource::Url(url) => Self::Url(url),
            ImageSource::Asset(path) => Self::Asset(path),
            ImageSource::Folder(path) => Self::Folder(path),
        }
    }
}

impl From<Image> for ImageSource {
    fn from(image: Image) -> Self {
        match image {
            Image::Url(url) => Self::Url(url),
            Image::Asset(path) => Self::Asset(path),
            Image::Folder(path) => Self::Folder(path),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Metadata {
    title: String,
    description: String,
    tagline: String,
    publisher: String,
    genres: Vec<String>,
    release: String,
    rating: Option<Rating>,
    age_rating: String,
    icon: Option<Image>,
    cover: Option<Image>,
    background: Option<Image>,
    logo: Option<Image>,
    screenshots: Vec<Image>,
    store_url: String,
    trailer: String,
}

impl From<GameMetadata> for Metadata {
    fn from(metadata: GameMetadata) -> Self {
        let GameMetadata {
            title,
            description,
            tagline,
            publisher,
            genres,
            release,
            rating,
            age_rating,
            icon,
            cover,
            background,
            logo,
            screenshots,
            store_url,
            trailer,
        } = metadata;
        Self {
            title,
            description,
            tagline,
            publisher,
            genres,
            release,
            rating,
            age_rating,
            icon: icon.map(Image::from),
            cover: cover.map(Image::from),
            background: background.map(Image::from),
            logo: logo.map(Image::from),
            screenshots: screenshots.into_iter().map(Image::from).collect(),
            store_url,
            trailer,
        }
    }
}

impl From<Metadata> for GameMetadata {
    fn from(metadata: Metadata) -> Self {
        let Metadata {
            title,
            description,
            tagline,
            publisher,
            genres,
            release,
            rating,
            age_rating,
            icon,
            cover,
            background,
            logo,
            screenshots,
            store_url,
            trailer,
        } = metadata;
        Self {
            title,
            description,
            tagline,
            publisher,
            genres,
            release,
            rating,
            age_rating,
            icon: icon.map(ImageSource::from),
            cover: cover.map(ImageSource::from),
            background: background.map(ImageSource::from),
            logo: logo.map(ImageSource::from),
            screenshots: screenshots.into_iter().map(ImageSource::from).collect(),
            store_url,
            trailer,
        }
    }
}

/// A whole release: the body the core reads by its id.
#[derive(Serialize, Deserialize)]
struct Body {
    id: String,
    topic: String,
    title_id: String,
    title_ids: Vec<String>,
    platform: String,
    system: String,
    title: String,
    version: String,
    region: String,
    size_bytes: Option<u64>,
    added: String,
    description: String,
    torrent: String,
    seeders: Option<u64>,
    leechers: Option<u64>,
    counted_at: String,
    image_urls: Vec<String>,
    store: String,
    hidden: bool,
    favorite: bool,
    metadata: Option<Metadata>,
    facts: Vec<Fact>,
    install_warning: Option<String>,
}

impl From<Release> for Body {
    fn from(release: Release) -> Self {
        let Release {
            id,
            topic,
            title_id,
            title_ids,
            platform,
            system,
            title,
            version,
            region,
            size_bytes,
            added,
            description,
            torrent,
            seeders,
            leechers,
            counted_at,
            image_urls,
            store,
            hidden,
            favorite,
            metadata,
            facts,
            install_warning,
        } = release;
        Self {
            id,
            topic,
            title_id,
            title_ids,
            platform,
            system,
            title,
            version,
            region,
            size_bytes,
            added,
            description,
            torrent,
            seeders,
            leechers,
            counted_at,
            image_urls,
            store,
            hidden,
            favorite,
            metadata: metadata.map(Metadata::from),
            facts,
            install_warning,
        }
    }
}

impl From<Body> for Release {
    fn from(body: Body) -> Self {
        let Body {
            id,
            topic,
            title_id,
            title_ids,
            platform,
            system,
            title,
            version,
            region,
            size_bytes,
            added,
            description,
            torrent,
            seeders,
            leechers,
            counted_at,
            image_urls,
            store,
            hidden,
            favorite,
            metadata,
            facts,
            install_warning,
        } = body;
        Self {
            id,
            topic,
            title_id,
            title_ids,
            platform,
            system,
            title,
            version,
            region,
            size_bytes,
            added,
            description,
            torrent,
            seeders,
            leechers,
            counted_at,
            image_urls,
            store,
            hidden,
            favorite,
            metadata: metadata.map(GameMetadata::from),
            facts,
            install_warning,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Art {
    publisher: String,
    genres: Vec<String>,
    release: String,
    icon: Option<Image>,
    cover: Option<Image>,
    background: Option<Image>,
    logo: Option<Image>,
}

/// A release's head: what the core holds of it.
#[derive(Serialize, Deserialize)]
struct Head {
    id: String,
    topic: String,
    title_id: String,
    title_ids: Vec<String>,
    platform: String,
    system: String,
    title: String,
    version: String,
    region: String,
    size_bytes: Option<u64>,
    added: String,
    counted_at: String,
    store: String,
    hidden: bool,
    favorite: bool,
    seeders: Option<u64>,
    has_torrent: bool,
    picture: Option<String>,
    facts: Vec<Fact>,
    art: Option<Art>,
}

impl From<ReleaseHead> for Head {
    fn from(head: ReleaseHead) -> Self {
        let ReleaseHead {
            id,
            topic,
            title_id,
            title_ids,
            platform,
            system,
            title,
            version,
            region,
            size_bytes,
            added,
            counted_at,
            store,
            hidden,
            favorite,
            seeders,
            has_torrent,
            picture,
            facts,
            art,
        } = head;
        let art = art.map(|art| {
            let HeadArt { publisher, genres, release, icon, cover, background, logo } = *art;
            Art {
                publisher,
                genres,
                release,
                icon: icon.map(Image::from),
                cover: cover.map(Image::from),
                background: background.map(Image::from),
                logo: logo.map(Image::from),
            }
        });
        Self {
            id,
            topic,
            title_id,
            title_ids,
            platform,
            system,
            title,
            version,
            region,
            size_bytes,
            added,
            counted_at,
            store,
            hidden,
            favorite,
            seeders,
            has_torrent,
            picture,
            facts,
            art,
        }
    }
}

impl From<Head> for ReleaseHead {
    fn from(head: Head) -> Self {
        let Head {
            id,
            topic,
            title_id,
            title_ids,
            platform,
            system,
            title,
            version,
            region,
            size_bytes,
            added,
            counted_at,
            store,
            hidden,
            favorite,
            seeders,
            has_torrent,
            picture,
            facts,
            art,
        } = head;
        let art = art.map(|art| {
            let Art { publisher, genres, release, icon, cover, background, logo } = art;
            Box::new(HeadArt {
                publisher,
                genres,
                release,
                icon: icon.map(ImageSource::from),
                cover: cover.map(ImageSource::from),
                background: background.map(ImageSource::from),
                logo: logo.map(ImageSource::from),
            })
        });
        Self {
            id,
            topic,
            title_id,
            title_ids,
            platform,
            system,
            title,
            version,
            region,
            size_bytes,
            added,
            counted_at,
            store,
            hidden,
            favorite,
            seeders,
            has_torrent,
            picture,
            facts,
            art,
        }
    }
}

/// What tells a catalog's kept copy apart: the records' format, the app that wrote them, and
/// the copy's name. A stamp of another format or app is no copy.
#[derive(Serialize, Deserialize, PartialEq)]
pub struct Stamp {
    pub format: u32,
    pub app: String,
    pub copy: String,
}

impl Stamp {
    /// The stamp of `copy` as this app writes it.
    pub fn of(copy: &str) -> Self {
        Self { format: FORMAT, app: env!("CARGO_PKG_VERSION").to_owned(), copy: copy.to_owned() }
    }
}

/// The record of a stamp.
pub fn stamp(stamp: &Stamp) -> Result<Vec<u8>, String> {
    postcard::to_allocvec(stamp).map_err(|e| e.to_string())
}

/// The stamp a record holds.
pub fn read_stamp(bytes: &[u8]) -> Result<Stamp, String> {
    postcard::from_bytes(bytes).map_err(|e| e.to_string())
}

/// The record of a catalog's heads, in their order.
pub fn heads(heads: Vec<ReleaseHead>) -> Result<Vec<u8>, String> {
    let heads: Vec<Head> = heads.into_iter().map(Head::from).collect();
    postcard::to_allocvec(&heads).map_err(|e| e.to_string())
}

/// The heads a record holds.
pub fn read_heads(bytes: &[u8]) -> Result<Vec<ReleaseHead>, String> {
    let heads: Vec<Head> = postcard::from_bytes(bytes).map_err(|e| e.to_string())?;
    Ok(heads.into_iter().map(ReleaseHead::from).collect())
}

/// The record of `release`.
pub fn body(release: &Release) -> Result<Vec<u8>, String> {
    postcard::to_allocvec(&Body::from(release.clone())).map_err(|e| e.to_string())
}

/// The release a record holds.
pub fn release(bytes: &[u8]) -> Result<Release, String> {
    postcard::from_bytes::<Body>(bytes).map(Release::from).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use launcher_api::Release;
    use launcher_core::ReleaseHead;
    use launcher_testkit::contract::full_release;

    #[test]
    fn a_release_comes_back_from_its_record_as_it_went_in() {
        for kept in [full_release("aa"), Release::default()] {
            let bytes = super::body(&kept).unwrap();
            assert_eq!(super::release(&bytes).unwrap(), kept, "{bytes:?}");
        }
    }

    #[test]
    fn heads_come_back_from_their_record_as_they_went_in() {
        let heads = vec![ReleaseHead::of(&full_release("aa")), ReleaseHead::of(&Release::default())];
        let bytes = super::heads(heads.clone()).unwrap();
        assert_eq!(super::read_heads(&bytes).unwrap(), heads);
    }
}
