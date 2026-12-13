//! Fixture builders: the catalog the server lists, the addons on disk, the signed-in user and the settings. The harness
//! ships no fixture data, each scene or test builds the [`World`] it needs. The harness writes its files into a
//! temporary folder and serves its responses (see `transport`).
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use cam_core::Backend;
use cam_core::api::{AddonManifest, AddonSafety, ApplicationRelease, Release, SafetyStatus, SafetyVerdict, Tag};
use cam_core::config::{AccentColorId, AddonSort, AddonViewMode, Ui};
use cam_core::paths::Paths;
use chrono::{DateTime, Duration, TimeZone, Utc};
use image::{ImageFormat, Rgba, RgbaImage};
use serde_json::json;

use super::transport::{Reply, Routes};

/// The version the app runs as under the harness. Test builds are `dev`, which no release is newer than, so the
/// harness gives the app a release version for the update check to compare with.
pub const APP_VERSION: &str = "4.0.2";

/// The time the harness freezes the app's clock at. Fixture dates are this minus a number of days, so "3d ago" and
/// "NEW" stay the same on every run.
pub fn frozen_now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 6, 15, 12, 0, 0).unwrap()
}

fn days_ago(days: i64) -> DateTime<Utc> {
    frozen_now() - Duration::days(days)
}

/// One catalog entry. Every field has a default, so `Listing::new("Name")` is a valid addon with one release.
#[derive(Clone)]
pub struct Listing {
    pub name: String,
    pub alias: String,
    pub author: String,
    pub description: String,
    pub tags: Vec<String>,
    pub downloads: i64,
    pub like_percent: Option<i8>,
    pub added_days_ago: i64,
    /// Release tags, newest first, each a week older than the one before it.
    pub releases: Vec<String>,
    pub latest_days_ago: i64,
    pub dependencies: Vec<String>,
    pub library: bool,
    pub warning: Option<String>,
    /// Script safety review of the latest release, `None` means it ships no scripts.
    pub safety: Option<AddonSafety>,
    /// Markdown served as the README, `# alias` and the description when `None`.
    pub readme: Option<String>,
    pub banner: bool,
    /// Colour of the generated icon and banner.
    pub color: [u8; 3],
}

impl Listing {
    pub fn new(name: impl Into<String>) -> Self {
        let name = name.into();
        let seed = hash(&name);
        Self {
            alias: name.clone(),
            author: "Author".to_owned(),
            description: String::new(),
            tags: Vec::new(),
            downloads: 0,
            like_percent: None,
            added_days_ago: 60,
            releases: vec!["v1.0.0".to_owned()],
            latest_days_ago: 30,
            dependencies: Vec::new(),
            library: false,
            warning: None,
            safety: None,
            readme: None,
            banner: false,
            color: [(seed % 200 + 40) as u8, (seed / 200 % 200 + 40) as u8, (seed / 40_000 % 200 + 40) as u8],
            name,
        }
    }

    pub fn alias(mut self, alias: impl Into<String>) -> Self {
        self.alias = alias.into();
        self
    }

    pub fn author(mut self, author: impl Into<String>) -> Self {
        self.author = author.into();
        self
    }

    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    pub fn tags(mut self, tags: &[&str]) -> Self {
        self.tags = tags.iter().map(|t| (*t).to_owned()).collect();
        self
    }

    pub fn downloads(mut self, downloads: i64) -> Self {
        self.downloads = downloads;
        self
    }

    pub fn liked(mut self, percent: i8) -> Self {
        self.like_percent = Some(percent);
        self
    }

    pub fn added_days_ago(mut self, days: i64) -> Self {
        self.added_days_ago = days;
        self
    }

    /// Release tags, newest first.
    pub fn releases(mut self, tags: &[&str]) -> Self {
        self.releases = tags.iter().map(|t| (*t).to_owned()).collect();
        self
    }

    pub fn latest_days_ago(mut self, days: i64) -> Self {
        self.latest_days_ago = days;
        self
    }

    pub fn depends_on(mut self, names: &[&str]) -> Self {
        self.dependencies = names.iter().map(|n| (*n).to_owned()).collect();
        self
    }

    pub fn library(mut self) -> Self {
        self.library = true;
        self
    }

    pub fn warning(mut self, warning: impl Into<String>) -> Self {
        self.warning = Some(warning.into());
        self
    }

    /// The latest release ships scripts a moderator has not reviewed yet.
    pub fn safety_pending(mut self) -> Self {
        let release_tag = self.releases[0].clone();
        self.safety = Some(AddonSafety { status: SafetyStatus::Pending, verdict: None, summary: None, release_tag });
        self
    }

    /// The latest release has not been checked for scripts yet.
    pub fn safety_unscanned(mut self) -> Self {
        let release_tag = self.releases[0].clone();
        self.safety = Some(AddonSafety { status: SafetyStatus::Unscanned, verdict: None, summary: None, release_tag });
        self
    }

    /// The latest release ships scripts a moderator reviewed with this verdict and summary.
    pub fn safety_reviewed(mut self, verdict: SafetyVerdict, summary: impl Into<String>) -> Self {
        let release_tag = self.releases[0].clone();
        self.safety = Some(AddonSafety {
            status: SafetyStatus::Approved,
            verdict: Some(verdict),
            summary: Some(summary.into()),
            release_tag,
        });
        self
    }

    pub fn readme(mut self, markdown: impl Into<String>) -> Self {
        self.readme = Some(markdown.into());
        self
    }

    pub fn banner(mut self) -> Self {
        self.banner = true;
        self
    }

    pub fn color(mut self, color: [u8; 3]) -> Self {
        self.color = color;
        self
    }

    fn repo(&self) -> String {
        format!("{}/{}", self.author.to_lowercase(), self.name.to_lowercase())
    }

    fn icon_url(&self) -> String {
        format!(
            "https://assets.gaijin.dev/icons/00000000-0000-4000-8000-{:012x}.png",
            hash(&self.name) & 0xffff_ffff_ffff
        )
    }

    fn manifest(&self) -> AddonManifest {
        AddonManifest {
            name: self.name.clone(),
            alias: self.alias.clone(),
            dependencies: self.dependencies.clone(),
            description: self.description.clone(),
            author: self.author.clone(),
            repo: self.repo(),
            branch: "main".to_owned(),
            icon: Some(self.icon_url()),
            tags: self.tags.clone(),
            downloads: self.downloads,
            like_percent: self.like_percent,
            votes: self.like_percent.map(|_| self.downloads / 40),
            kofi: None,
            added_at: Some(days_ago(self.added_days_ago)),
            warning: self.warning.clone(),
            library: self.library,
            safety: self.safety.clone(),
        }
    }

    fn release_list(&self) -> Vec<Release> {
        assert!(!self.releases.is_empty(), "{} has no releases", self.name);
        self.releases
            .iter()
            .enumerate()
            .map(|(age, tag)| {
                let digest = hex_digest(hash(&self.name) ^ age as u64);
                Release {
                    zipball_url: format!("https://example.invalid/{}/{tag}.zip", self.name),
                    tag_name: tag.clone(),
                    body: format!("## {tag}\n\n- Changes in {tag}\n"),
                    published_at: Some(days_ago(self.latest_days_ago + 7 * age as i64)),
                    tag: Tag { r#ref: format!("refs/tags/{tag}"), sha: digest[..40].to_owned(), ..Tag::default() },
                    sha256: digest,
                    size_bytes: 48_000,
                }
            })
            .collect()
    }
}

/// An addon in the game's addon folder.
#[derive(Clone)]
pub enum Install {
    /// Installed from the catalog at this release tag.
    Managed { name: String, tag: String },
    /// Copied in by hand: the app knows its folder only.
    Manual { name: String },
}

#[derive(Clone)]
pub struct FixtureUser {
    pub username: String,
    pub discord_id: String,
}

/// Everything the app sees on start. [`World::new`] is empty: no catalog, nothing installed, signed out.
#[derive(Clone, Default)]
pub struct World {
    pub catalog: Vec<Listing>,
    pub installed: Vec<Install>,
    pub user: Option<FixtureUser>,
    pub ui: Ui,
    /// A newer app version the update check reports.
    pub app_update: Option<String>,
    /// What the update check reports on the beta channel. Without it, the beta channel answers like the stable one.
    pub beta_update: Option<String>,
    /// The "Receive beta updates" setting.
    pub beta_updates: bool,
    /// `ArcheAge.log` in the game folder, which the Troubleshooting page reads.
    pub game_log: Option<String>,
    /// `(method, target, reply)` served after the generated answers, so they replace them. The target is a path
    /// like `/addons` or a full image URL.
    pub replies: Vec<(String, String, Reply)>,
}

/// The avatar hash of the fixture user, the app builds the Discord CDN URL from it.
const AVATAR: &str = "fixture";

impl World {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn addon(mut self, listing: Listing) -> Self {
        self.catalog.push(listing);
        self
    }

    /// Adds `count` generated catalog entries, for long lists.
    pub fn generated_addons(mut self, count: usize) -> Self {
        const TAGS: [&[&str]; 4] = [&["UI"], &["Combat"], &["Economy", "UI"], &["Utility"]];
        let start = self.catalog.len();
        for index in start..start + count {
            self.catalog.push(
                Listing::new(format!("Generated{index:03}"))
                    .alias(format!("Generated Addon {index:03}"))
                    .description("A generated catalog entry.")
                    .tags(TAGS[index % TAGS.len()])
                    .downloads((index as i64 * 7919) % 20_000)
                    .liked((50 + index % 50) as i8)
                    .latest_days_ago(5 + (index % 60) as i64),
            );
        }
        self
    }

    /// Installs catalog addon `name` at release `tag`, managed by the app.
    pub fn installed(mut self, name: &str, tag: &str) -> Self {
        self.installed.push(Install::Managed { name: name.to_owned(), tag: tag.to_owned() });
        self
    }

    /// An addon folder the app didn't install.
    pub fn manual(mut self, name: &str) -> Self {
        self.installed.push(Install::Manual { name: name.to_owned() });
        self
    }

    pub fn signed_in(mut self, username: &str) -> Self {
        self.user = Some(FixtureUser { username: username.to_owned(), discord_id: "100000000000000001".to_owned() });
        self
    }

    pub fn view_mode(mut self, mode: AddonViewMode) -> Self {
        self.ui.addon_view_mode = mode;
        self
    }

    pub fn sort(mut self, sort: AddonSort) -> Self {
        self.ui.addon_sort = sort;
        self
    }

    pub fn accent(mut self, accent: AccentColorId) -> Self {
        self.ui.accent_color = accent;
        self
    }

    pub fn app_update(mut self, version: &str) -> Self {
        self.app_update = Some(version.to_owned());
        self
    }

    /// The version the beta channel reports, `?channel=beta` of the update check.
    pub fn beta_update(mut self, version: &str) -> Self {
        self.beta_update = Some(version.to_owned());
        self
    }

    /// Turns on the "Receive beta updates" setting.
    pub fn beta_updates(mut self) -> Self {
        self.beta_updates = true;
        self
    }

    pub fn game_log(mut self, log: &str) -> Self {
        self.game_log = Some(log.to_owned());
        self
    }

    /// Answers `method target` with `reply`, replacing what the world would serve, e.g.
    /// `.reply("GET", "/addons", Reply::error(500, "down"))`.
    pub fn reply(mut self, method: &str, target: &str, reply: Reply) -> Self {
        self.replies.push((method.to_owned(), target.to_owned(), reply));
        self
    }

    fn listing(&self, name: &str) -> &Listing {
        self.catalog.iter().find(|l| l.name == name).unwrap_or_else(|| panic!("{name} is not in the world's catalog"))
    }

    /// Writes the settings, the game folder and the installed addons under `root`, signs the session in or out and
    /// loads `routes` with the server's answers. Returns the backend the app runs on.
    pub fn install(&self, root: &Path, routes: &Routes) -> Arc<Backend> {
        let paths = Paths {
            config: root.join("config"),
            cache: root.join("cache"),
            install_root: root.join("installs"),
            #[cfg(unix)]
            socket: root.join("instance.sock"),
            sandboxed: true,
        };
        let aac = root.join("AAC");
        std::fs::create_dir_all(aac.join("Addon")).unwrap();
        // The game writes addons.txt, empty until an addon is installed.
        std::fs::write(aac.join("Addon").join("addons.txt"), "").unwrap();
        std::fs::create_dir_all(&paths.install_root).unwrap();
        if let Some(log) = &self.game_log {
            std::fs::write(aac.join("ArcheAge.log"), log).unwrap();
        }

        let backend = Backend::new(paths);
        let (ui, beta_updates) = (self.ui, self.beta_updates);
        backend
            .config
            .update(|general, settings| {
                general.auto_detect_path = false;
                general.aac_path = aac.to_string_lossy().into_owned();
                general.beta_updates = beta_updates;
                *settings = ui;
            })
            .unwrap();
        backend.config.load().unwrap();

        let dir = backend.addon_dir().unwrap();
        for install in &self.installed {
            let name = match install {
                Install::Managed { name, .. } | Install::Manual { name } => name,
            };
            let folder = aac.join("Addon").join(name);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("main.lua"), format!("-- {name}\n")).unwrap();
            dir.add_to_addons_txt(name).unwrap();
            if let Install::Managed { name, tag } = install {
                let listing = self.listing(name);
                let releases = listing.release_list();
                let release = releases
                    .iter()
                    .find(|r| &r.tag_name == tag)
                    .unwrap_or_else(|| panic!("{name} has no release {tag}"));
                dir.add_managed_addon(&listing.manifest(), release).unwrap();
            }
        }

        match &self.user {
            Some(_) => cam_core::auth::set_token("fixture-session"),
            None => cam_core::auth::clear_token(),
        }
        self.serve(routes);
        Arc::new(backend)
    }

    fn serve(&self, routes: &Routes) {
        let manifests: Vec<AddonManifest> = self.catalog.iter().map(Listing::manifest).collect();
        routes.insert("GET", "/addons", Reply::json(&manifests));

        let with_tag = |r: &Release| json!({ "release": r, "tag": r.tag });
        let mut latest = serde_json::Map::new();
        for listing in &self.catalog {
            let name = &listing.name;
            let releases = listing.release_list();
            latest.insert(name.clone(), with_tag(&releases[0]));
            routes.insert("GET", &format!("/addon/{name}/release/latest"), Reply::envelope(&with_tag(&releases[0])));
            routes.insert("GET", &format!("/addon/{name}/releases"), Reply::envelope(&releases));
            routes.insert("GET", &format!("/addon/{name}/my-rating"), Reply::envelope(&json!({ "rating": 0 })));
            let repo = listing.repo();
            let readme =
                listing.readme.clone().unwrap_or_else(|| format!("# {}\n\n{}\n", listing.alias, listing.description));
            routes.insert("GET", &format!("/raw/{repo}/refs/heads/main/README.md"), Reply::text(readme));
            let banner = format!("https://raw.githubusercontent.com/{repo}/main/banner.png");
            routes.insert(
                "GET",
                &banner,
                if listing.banner { Reply::png(banner_png(listing.color)) } else { Reply::missing() },
            );
            routes.insert("GET", &listing.icon_url(), Reply::png(icon(listing.color)));
        }
        routes.insert("POST", "/latest_releases", Reply::envelope(&latest));

        let app_release = |version: String| ApplicationRelease {
            version,
            url: "https://example.invalid/classic-addon-manager.exe".to_owned(),
            checksum: "0".repeat(64),
            ..Default::default()
        };
        let stable = self.app_update.clone().unwrap_or_else(|| APP_VERSION.to_owned());
        routes.insert("GET", "/latest_application_release", Reply::envelope(&app_release(stable)));
        if let Some(beta) = &self.beta_update {
            let reply = Reply::envelope(&app_release(beta.clone()));
            routes.insert("GET", "/latest_application_release?channel=beta", reply);
        }

        if let Some(user) = &self.user {
            let me = json!({ "username": user.username, "avatar": AVATAR, "discord_id": user.discord_id });
            routes.insert("GET", "/me", Reply::json(&me));
            routes.insert("GET", "/me/addons", Reply::envelope(&Vec::<AddonManifest>::new()));
            let avatar = format!("https://cdn.discordapp.com/avatars/{}/{AVATAR}.png", user.discord_id);
            routes.insert("GET", &avatar, Reply::png(icon([88, 101, 242])));
        }

        for (method, target, reply) in &self.replies {
            routes.insert(method, target, reply.clone());
        }
    }
}

/// A 64x64 PNG: a rounded square in `color` with a lighter band, so icons tell apart in screenshots.
fn icon([r, g, b]: [u8; 3]) -> Vec<u8> {
    let image = RgbaImage::from_fn(64, 64, |x, y| {
        let (dx, dy) = ((x as i32 - 31).abs().max(0), (y as i32 - 31).abs().max(0));
        let corner = (dx - 20).max(0).pow(2) + (dy - 20).max(0).pow(2);
        if corner > 12 * 12 {
            return Rgba([0, 0, 0, 0]);
        }
        let light = |c: u8| if (20..30).contains(&y) { c.saturating_add(60) } else { c };
        Rgba([light(r), light(g), light(b), 255])
    });
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png).unwrap();
    png.into_inner()
}

/// A 960x240 PNG banner: `color` fading to the app's background from left to right.
fn banner_png([r, g, b]: [u8; 3]) -> Vec<u8> {
    let image = RgbaImage::from_fn(960, 240, |x, _| {
        let t = x as f32 / 959.0;
        let mix = |c: u8| (c as f32 * (1.0 - t) + 24.0 * t) as u8;
        Rgba([mix(r), mix(g), mix(b), 255])
    });
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png).unwrap();
    png.into_inner()
}

/// FNV-1a: a stable seed per name for colours, digests and icon URLs.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// 64 lowercase hex digits that look like a SHA-256 and are the same for the same `seed` (splitmix64).
fn hex_digest(seed: u64) -> String {
    let mut state = seed;
    (0..4)
        .map(|_| {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            format!("{:016x}", z ^ (z >> 31))
        })
        .collect()
}
