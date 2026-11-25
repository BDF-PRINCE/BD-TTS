//! YouTube Data API v3 publishing.
//!
//! This module is deliberately separate from the local export pipeline. It
//! owns the OAuth loopback flow, encrypted refresh-token storage, resumable
//! video upload, caption and thumbnail attachment, and scheduling metadata.
//! The final transfer is only reachable through an explicit human approval
//! flag; no automatic path calls it.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::caption::cues::CueSettings;
use crate::caption::formats::{self, CaptionFormat};
use crate::caption::manifest;
use crate::net::http::{HttpClient, UreqClient};
use crate::paths;

pub const AUTH_HOST: &str = "accounts.google.com";
pub const REDIRECT_PORT: u16 = 8724;
const SCOPES: &str = "https://www.googleapis.com/auth/youtube.upload https://www.googleapis.com/auth/youtube.force-ssl";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const UPLOAD_URL: &str = "https://www.googleapis.com/upload/youtube/v3/videos";
const CAPTIONS_URL: &str = "https://www.googleapis.com/upload/youtube/v3/captions";
const THUMBNAILS_URL: &str = "https://www.googleapis.com/upload/youtube/v3/thumbnails/set";
const MAX_THUMBNAIL: u64 = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Privacy {
    Public,
    Unlisted,
    #[default]
    Private,
}

impl Privacy {
    pub const ALL: [Privacy; 3] = [Privacy::Public, Privacy::Unlisted, Privacy::Private];

    pub fn label(self) -> &'static str {
        match self {
            Privacy::Public => "Public",
            Privacy::Unlisted => "Unlisted",
            Privacy::Private => "Private",
        }
    }

    fn api_value(self) -> &'static str {
        match self {
            Privacy::Public => "public",
            Privacy::Unlisted => "unlisted",
            Privacy::Private => "private",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct PublishRequest {
    pub video: PathBuf,
    pub title: String,
    pub description: String,
    pub tags: Vec<String>,
    pub category_id: String,
    pub privacy: Privacy,
    /// RFC3339 timestamp. When present YouTube requires private visibility.
    pub publish_at: Option<String>,
    pub thumbnail: Option<PathBuf>,
    /// A caption file; the Production page fills this with an auto-generated
    /// SRT from the newest export unless the user chooses another file.
    pub caption: Option<PathBuf>,
    pub caption_language: String,
    pub caption_name: String,
    pub made_for_kids: bool,
}

impl PublishRequest {
    /// A complete, human-readable summary for the approval panel.
    pub fn approval_summary(&self) -> String {
        let when = self.publish_at.as_deref().unwrap_or("immediately");
        format!(
            "{}\n{} · {} · category {}\nSchedule: {}\nCaptions: {}\nThumbnail: {}",
            self.title,
            self.video.display(),
            self.privacy.label(),
            self.category_id,
            when,
            self.caption
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "none".to_string()),
            self.thumbnail
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "none".to_string())
        )
    }
}

#[derive(Clone, Debug)]
pub enum PublishEvent {
    Stage(&'static str),
    Done {
        video_id: String,
        url: String,
        warnings: Vec<String>,
    },
    Failed(String),
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TokenRecord {
    pub refresh_token: String,
    pub access_token: String,
    pub expires_at: u64,
}

#[derive(Clone, Debug)]
pub struct ConnectionInfo {
    pub expires_at: u64,
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Starts the official loopback OAuth flow and opens the consent page. The
/// worker waits up to five minutes for the redirected code.
pub fn begin_auth(
    client_id: String,
    client_secret: String,
) -> Result<Receiver<Result<ConnectionInfo, String>>, String> {
    if client_id.trim().is_empty() {
        return Err(
            "Add your Google OAuth client ID in the Publishing settings first.".to_string(),
        );
    }
    let listener = TcpListener::bind(("127.0.0.1", REDIRECT_PORT)).map_err(|error| {
        format!("The OAuth callback port {REDIRECT_PORT} is unavailable: {error}")
    })?;
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("The OAuth callback could not be configured: {error}"))?;
    let state = random_base64(24)?;
    let verifier = random_base64(48)?;
    let challenge = base64_url(&Sha256::digest(verifier.as_bytes()));
    let redirect = format!("http://127.0.0.1:{REDIRECT_PORT}");
    let auth_url = format!(
        "https://{AUTH_HOST}/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code&scope={}&access_type=offline&prompt=consent&code_challenge={}&code_challenge_method=S256&state={}",
        percent_encode(client_id.trim()),
        percent_encode(&redirect),
        percent_encode(SCOPES),
        percent_encode(&challenge),
        percent_encode(&state)
    );
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("bd-tts-youtube-auth".into())
        .spawn(move || {
            let result = auth_worker(
                listener,
                client_id,
                client_secret,
                redirect,
                verifier,
                state,
            );
            let _ = sender.send(result);
        })
        .map_err(|error| format!("The OAuth worker could not start: {error}"))?;
    crate::sys::open_url(&auth_url)
        .map_err(|error| format!("The browser could not be opened for sign-in: {error}"))?;
    Ok(receiver)
}

fn auth_worker(
    listener: TcpListener,
    client_id: String,
    client_secret: String,
    redirect: String,
    verifier: String,
    state: String,
) -> Result<ConnectionInfo, String> {
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
                let mut reader = BufReader::new(match stream.try_clone() {
                    Ok(clone) => clone,
                    Err(error) => {
                        return Err(format!("The OAuth callback could not be read: {error}"))
                    }
                });
                let mut request_line = String::new();
                reader
                    .read_line(&mut request_line)
                    .map_err(|error| format!("The OAuth callback was incomplete: {error}"))?;
                let target = request_line.split_whitespace().nth(1).unwrap_or("/");
                let query = target.split_once('?').map(|(_, query)| query).unwrap_or("");
                let fields = query_fields(query);
                let error = fields.get("error").cloned();
                let callback_state = fields.get("state").cloned().unwrap_or_default();
                let code = fields.get("code").cloned().unwrap_or_default();
                let body = if let Some(error) = &error {
                    format!("Google returned {error}. You can close this tab.")
                } else if callback_state != state {
                    "The sign-in state did not match. You can close this tab and try again."
                        .to_string()
                } else if code.is_empty() {
                    "No authorization code arrived. You can close this tab and try again."
                        .to_string()
                } else {
                    "BD-TTS is connected to YouTube. You can close this tab.".to_string()
                };
                let html = format!(
                    "<!doctype html><meta charset=\"utf-8\"><title>BD-TTS</title><body style=\"font:16px system-ui;margin:3rem;max-width:42rem\"><h1>BD-TTS</h1><p>{body}</p></body>"
                );
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                    html.len()
                );
                let _ = stream.write_all(response.as_bytes());
                if let Some(error) = error {
                    return Err(format!("Google refused the sign-in: {error}"));
                }
                if callback_state != state {
                    return Err("The OAuth state did not match. Nothing was saved.".to_string());
                }
                if code.is_empty() {
                    return Err("The OAuth callback did not contain a code.".to_string());
                }
                let token = exchange_code(&client_id, &client_secret, &redirect, &verifier, &code)?;
                save_token(&token)?;
                return Ok(ConnectionInfo {
                    expires_at: token.expires_at,
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err("The YouTube sign-in timed out after five minutes.".to_string());
                }
                std::thread::sleep(Duration::from_millis(75));
            }
            Err(error) => return Err(format!("The OAuth callback failed: {error}")),
        }
    }
}

fn exchange_code(
    client_id: &str,
    client_secret: &str,
    redirect: &str,
    verifier: &str,
    code: &str,
) -> Result<TokenRecord, String> {
    let client = UreqClient::new();
    let mut form = vec![
        ("client_id", client_id),
        ("redirect_uri", redirect),
        ("grant_type", "authorization_code"),
        ("code", code),
        ("code_verifier", verifier),
    ];
    if !client_secret.trim().is_empty() {
        form.push(("client_secret", client_secret));
    }
    let response = client.post_form(
        TOKEN_URL,
        &[("content-type", "application/x-www-form-urlencoded")],
        &form,
    )?;
    let value = parse_json(&response.body)?;
    if response.status < 200 || response.status >= 300 {
        return Err(api_error(response.status, &value));
    }
    token_from_json(&value)
}

fn token_from_json(value: &serde_json::Value) -> Result<TokenRecord, String> {
    let access = value
        .get("access_token")
        .and_then(|value| value.as_str())
        .ok_or_else(|| "Google did not return an access token.".to_string())?;
    let refresh = value
        .get("refresh_token")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string();
    let expires = value
        .get("expires_in")
        .and_then(|value| value.as_u64())
        .unwrap_or(3_600);
    Ok(TokenRecord {
        refresh_token: refresh,
        access_token: access.to_string(),
        expires_at: now_epoch().saturating_add(expires.saturating_sub(30)),
    })
}

/// True when an encrypted refresh token exists. The Production page uses this
/// only for its status badge; a failed refresh is still reported on publish.
pub fn connected() -> bool {
    load_token().is_ok_and(|token| !token.refresh_token.is_empty())
}

/// Removes the encrypted token. Only the token is removed, never any video.
pub fn disconnect() -> Result<(), String> {
    let path = paths::youtube_token_path();
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("The YouTube token could not be removed: {error}")),
    }
}

fn access_token(client_id: &str, client_secret: &str) -> Result<String, String> {
    let mut token = load_token()?;
    if token.access_token.is_empty() || token.expires_at <= now_epoch() + 60 {
        if token.refresh_token.is_empty() {
            return Err("Connect a YouTube account first.".to_string());
        }
        let client = UreqClient::new();
        let mut form = vec![
            ("client_id", client_id),
            ("refresh_token", token.refresh_token.as_str()),
            ("grant_type", "refresh_token"),
        ];
        if !client_secret.trim().is_empty() {
            form.push(("client_secret", client_secret));
        }
        let response = client.post_form(
            TOKEN_URL,
            &[("content-type", "application/x-www-form-urlencoded")],
            &form,
        )?;
        let value = parse_json(&response.body)?;
        if response.status < 200 || response.status >= 300 {
            return Err(api_error(response.status, &value));
        }
        let fresh = token_from_json(&value)?;
        if token.refresh_token.is_empty() {
            token.refresh_token = fresh.refresh_token;
        }
        token.access_token = fresh.access_token;
        token.expires_at = fresh.expires_at;
        save_token(&token)?;
    }
    Ok(token.access_token)
}

pub fn spawn_publish(
    client_id: String,
    client_secret: String,
    request: PublishRequest,
    approved: bool,
    events: Sender<PublishEvent>,
) {
    std::thread::Builder::new()
        .name("bd-tts-youtube-upload".into())
        .spawn(move || {
            let result = publish(&client_id, &client_secret, &request, approved, &events);
            match result {
                Ok((video_id, url, warnings)) => {
                    let _ = events.send(PublishEvent::Done {
                        video_id,
                        url,
                        warnings,
                    });
                }
                Err(error) => {
                    let _ = events.send(PublishEvent::Failed(error));
                }
            }
        })
        .ok();
}

fn publish(
    client_id: &str,
    client_secret: &str,
    request: &PublishRequest,
    approved: bool,
    events: &Sender<PublishEvent>,
) -> Result<(String, String, Vec<String>), String> {
    if !approved {
        return Err(
            "Review the publishing summary and tick the approval box before uploading.".to_string(),
        );
    }
    let metadata = metadata_json(request)?;
    if !request.video.is_file() {
        return Err(format!(
            "The video file does not exist: {}",
            request.video.display()
        ));
    }
    if let Some(thumbnail) = &request.thumbnail {
        let size = fs::metadata(thumbnail)
            .map_err(|error| format!("The thumbnail cannot be read: {error}"))?
            .len();
        if size > MAX_THUMBNAIL {
            return Err("YouTube thumbnails must be 2 MB or smaller.".to_string());
        }
    }
    let token = access_token(client_id, client_secret)?;
    let video_bytes = fs::read(&request.video)
        .map_err(|error| format!("The video could not be read: {error}"))?;
    let content_type = video_content_type(&request.video);
    let agent = upload_agent();
    let _ = events.send(PublishEvent::Stage("Opening a resumable upload"));
    let init = agent
        .post(format!(
            "{UPLOAD_URL}?uploadType=resumable&part=snippet,status"
        ))
        .header("Authorization", &format!("Bearer {token}"))
        .header("Content-Type", "application/json; charset=UTF-8")
        .header("X-Upload-Content-Type", content_type)
        .header("X-Upload-Content-Length", &video_bytes.len().to_string())
        .send(metadata.as_bytes())
        .map_err(|error| format!("YouTube could not open the upload: {error}"))?;
    let status = init.status().as_u16();
    let location = init
        .headers()
        .get("location")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_string());
    let init_body = read_body(init)?;
    if !(200..300).contains(&status) {
        return Err(api_error(
            status,
            &parse_json(&init_body).unwrap_or_default(),
        ));
    }
    let location = location.ok_or_else(|| {
        "YouTube accepted the upload request but did not return an upload URL.".to_string()
    })?;
    let _ = events.send(PublishEvent::Stage("Uploading the video"));
    let upload = agent
        .put(&location)
        .header("Authorization", &format!("Bearer {token}"))
        .header("Content-Type", content_type)
        .header("Content-Length", &video_bytes.len().to_string())
        .send(&video_bytes)
        .map_err(|error| format!("The video upload failed: {error}"))?;
    let upload_status = upload.status().as_u16();
    let upload_body = read_body(upload)?;
    let upload_json = parse_json(&upload_body).unwrap_or_default();
    if !(200..300).contains(&upload_status) {
        return Err(api_error(upload_status, &upload_json));
    }
    let video_id = upload_json
        .get("id")
        .and_then(|value| value.as_str())
        .ok_or_else(|| "YouTube accepted the video but did not return its id.".to_string())?
        .to_string();
    let mut warnings = Vec::new();
    if let Some(caption) = &request.caption {
        let _ = events.send(PublishEvent::Stage("Attaching captions"));
        if let Err(error) = attach_caption(&agent, &token, &video_id, request, caption) {
            warnings.push(error);
        }
    }
    if let Some(thumbnail) = &request.thumbnail {
        let _ = events.send(PublishEvent::Stage("Uploading the thumbnail"));
        if let Err(error) = attach_thumbnail(&agent, &token, &video_id, thumbnail) {
            warnings.push(error);
        }
    }
    Ok((
        video_id.clone(),
        format!("https://youtu.be/{video_id}"),
        warnings,
    ))
}

fn attach_caption(
    agent: &ureq::Agent,
    token: &str,
    video_id: &str,
    request: &PublishRequest,
    caption: &Path,
) -> Result<(), String> {
    if !caption.is_file() {
        return Err(format!(
            "The caption file does not exist: {}",
            caption.display()
        ));
    }
    let metadata = json!({
        "snippet": {
            "videoId": video_id,
            "language": if request.caption_language.trim().is_empty() { "en" } else { request.caption_language.trim() },
            "name": if request.caption_name.trim().is_empty() { "English" } else { request.caption_name.trim() },
            "isDraft": false
        }
    })
    .to_string();
    let document = fs::read_to_string(caption)
        .map_err(|error| format!("The caption file could not be read: {error}"))?;
    let boundary = format!("bdtts-{}", now_epoch());
    let multipart = format!(
        "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{metadata}\r\n--{boundary}\r\nContent-Type: application/octet-stream\r\n\r\n{document}\r\n--{boundary}--\r\n"
    );
    let response = agent
        .post(format!("{CAPTIONS_URL}?part=snippet&uploadType=multipart"))
        .header("Authorization", &format!("Bearer {token}"))
        .header(
            "Content-Type",
            &format!("multipart/related; boundary={boundary}"),
        )
        .send(multipart.as_bytes())
        .map_err(|error| format!("The caption upload failed: {error}"))?;
    let status = response.status().as_u16();
    let body = read_body(response)?;
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(api_error(status, &parse_json(&body).unwrap_or_default()))
    }
}

fn attach_thumbnail(
    agent: &ureq::Agent,
    token: &str,
    video_id: &str,
    thumbnail: &Path,
) -> Result<(), String> {
    let bytes =
        fs::read(thumbnail).map_err(|error| format!("The thumbnail could not be read: {error}"))?;
    let content_type = if thumbnail
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
    {
        "image/png"
    } else {
        "image/jpeg"
    };
    let response = agent
        .post(format!(
            "{THUMBNAILS_URL}?uploadType=media&videoId={video_id}"
        ))
        .header("Authorization", &format!("Bearer {token}"))
        .header("Content-Type", content_type)
        .send(&bytes)
        .map_err(|error| format!("The thumbnail upload failed: {error}"))?;
    let status = response.status().as_u16();
    let body = read_body(response)?;
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(api_error(status, &parse_json(&body).unwrap_or_default()))
    }
}

fn upload_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(600)))
        .http_status_as_error(false)
        .build()
        .into()
}

fn read_body(mut response: ureq::http::Response<ureq::Body>) -> Result<Vec<u8>, String> {
    response
        .body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_to_vec()
        .map_err(|error| format!("The YouTube response could not be read: {error}"))
}

fn parse_json(bytes: &[u8]) -> Result<serde_json::Value, String> {
    serde_json::from_slice(bytes)
        .map_err(|error| format!("YouTube returned an unreadable response: {error}"))
}

fn api_error(status: u16, value: &serde_json::Value) -> String {
    let message = value
        .get("error")
        .and_then(|error| error.get("message"))
        .and_then(|message| message.as_str())
        .unwrap_or("YouTube refused the request.");
    format!("YouTube error {status}: {message}")
}

fn video_content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "mkv" => "video/x-matroska",
        _ => "video/mp4",
    }
}

/// Builds the `snippet` and `status` JSON after validating the fields YouTube
/// will reject. Kept pure so the approval panel can show the same validation.
pub fn metadata_json(request: &PublishRequest) -> Result<String, String> {
    let title = request.title.trim();
    if title.is_empty() {
        return Err("A YouTube title is required.".to_string());
    }
    if title.chars().count() > 100 {
        return Err("YouTube titles are limited to 100 characters.".to_string());
    }
    if request.description.chars().count() > 5_000 {
        return Err("YouTube descriptions are limited to 5,000 characters.".to_string());
    }
    let tags: Vec<String> = request
        .tags
        .iter()
        .map(|tag| tag.trim().to_string())
        .filter(|tag| !tag.is_empty())
        .collect();
    let tag_bytes: usize = tags.iter().map(|tag| tag.len() + 1).sum();
    if tag_bytes > 500 {
        return Err("YouTube tags are limited to 500 characters in total.".to_string());
    }
    let category = if request.category_id.trim().is_empty() {
        "22"
    } else {
        request.category_id.trim()
    };
    if !category.chars().all(|ch| ch.is_ascii_digit()) {
        return Err(
            "The YouTube category must be a numeric id (22 is People & Blogs).".to_string(),
        );
    }
    if let Some(publish_at) = request
        .publish_at
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        if request.privacy != Privacy::Private {
            return Err("A scheduled upload must be set to Private.".to_string());
        }
        if !valid_rfc3339(publish_at.trim()) {
            return Err("The schedule must look like 2026-11-05T18:30:00Z.".to_string());
        }
    }
    let mut status = json!({
        "privacyStatus": request.privacy.api_value(),
        "selfDeclaredMadeForKids": request.made_for_kids,
    });
    if let Some(publish_at) = request
        .publish_at
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        status["publishAt"] = json!(publish_at.trim());
    }
    let value = json!({
        "snippet": {
            "title": title,
            "description": request.description.trim(),
            "tags": tags,
            "categoryId": category
        },
        "status": status
    });
    serde_json::to_string(&value)
        .map_err(|error| format!("Publishing metadata could not be built: {error}"))
}

/// The SRT the Publishing panel offers by default, generated from the newest
/// measured manifest. This is a real file, not a placeholder: YouTube receives
/// exactly what is written here.
pub fn auto_caption() -> Result<Option<PathBuf>, String> {
    let Some(entry) = manifest::list().into_iter().next() else {
        return Ok(None);
    };
    let cues = entry.manifest.cues(&CueSettings::default());
    if cues.is_empty() {
        return Ok(None);
    }
    let folder = paths::cache_dir().join("youtube");
    fs::create_dir_all(&folder)
        .map_err(|error| format!("The caption folder could not be created: {error}"))?;
    let path = folder.join(format!("captions-{}.srt", paths::timestamp_compact()));
    formats::write(&path, CaptionFormat::Srt, &cues)
        .map_err(|error| format!("The captions could not be prepared: {error}"))?;
    Ok(Some(path))
}

fn valid_rfc3339(value: &str) -> bool {
    let bytes = value.as_bytes();
    value.len() >= 20
        && bytes.get(4) == Some(&b'-')
        && bytes.get(7) == Some(&b'-')
        && bytes.get(10) == Some(&b'T')
        && bytes.get(13) == Some(&b':')
        && bytes.get(16) == Some(&b':')
        && (value.ends_with('Z') || value.len() >= 25)
}

fn query_fields(query: &str) -> std::collections::HashMap<String, String> {
    let mut fields = std::collections::HashMap::new();
    for pair in query.split('&') {
        if let Some((key, value)) = pair.split_once('=') {
            fields.insert(percent_decode(key), percent_decode(value));
        }
    }
    fields
}

fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&value[index + 1..index + 3], 16) {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(if bytes[index] == b'+' {
            b' '
        } else {
            bytes[index]
        });
        index += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn random_base64(bytes: usize) -> Result<String, String> {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer)
        .map_err(|error| format!("Secure random data is unavailable: {error}"))?;
    Ok(base64_url(&buffer))
}

fn base64_url(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let a = chunk[0];
        let b = chunk.get(1).copied().unwrap_or(0);
        let c = chunk.get(2).copied().unwrap_or(0);
        out.push(TABLE[(a >> 2) as usize] as char);
        out.push(TABLE[(((a & 0b11) << 4) | (b >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b & 0b1111) << 2) | (c >> 6)) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(c & 0b111111) as usize] as char);
        }
    }
    out
}

fn save_token(token: &TokenRecord) -> Result<(), String> {
    let path = paths::youtube_token_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("The token folder could not be created: {error}"))?;
    }
    let plain = serde_json::to_vec(token)
        .map_err(|error| format!("The YouTube token could not be serialised: {error}"))?;
    let protected = protect(&plain)?;
    let temp = PathBuf::from(format!("{}.partial", path.display()));
    fs::write(&temp, protected)
        .map_err(|error| format!("The YouTube token could not be written: {error}"))?;
    paths::replace_file(&temp, &path)
        .map_err(|error| format!("The YouTube token could not be moved into place: {error}"))
}

fn load_token() -> Result<TokenRecord, String> {
    let path = paths::youtube_token_path();
    let bytes = fs::read(&path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "No YouTube account is connected.".to_string()
        } else {
            format!("The YouTube token could not be read: {error}")
        }
    })?;
    let plain = unprotect(&bytes)?;
    serde_json::from_slice(&plain)
        .map_err(|error| format!("The YouTube token is unreadable: {error}"))
}

#[cfg(windows)]
fn protect(data: &[u8]) -> Result<Vec<u8>, String> {
    use std::ffi::c_void;
    use std::ptr;
    #[repr(C)]
    struct Blob {
        size: u32,
        data: *mut u8,
    }
    extern "system" {
        fn CryptProtectData(
            input: *const Blob,
            description: *const u16,
            entropy: *const Blob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }
    let input = Blob {
        size: data.len() as u32,
        data: data.as_ptr() as *mut u8,
    };
    let mut output = Blob {
        size: 0,
        data: ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &input,
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            1,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(format!(
            "Windows could not encrypt the YouTube token: {}",
            std::io::Error::last_os_error()
        ));
    }
    let result = unsafe { std::slice::from_raw_parts(output.data, output.size as usize).to_vec() };
    unsafe { LocalFree(output.data as *mut c_void) };
    Ok(result)
}

#[cfg(windows)]
fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    use std::ffi::c_void;
    use std::ptr;
    #[repr(C)]
    struct Blob {
        size: u32,
        data: *mut u8,
    }
    extern "system" {
        fn CryptUnprotectData(
            input: *const Blob,
            description: *mut *mut u16,
            entropy: *const Blob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }
    let input = Blob {
        size: data.len() as u32,
        data: data.as_ptr() as *mut u8,
    };
    let mut output = Blob {
        size: 0,
        data: ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            1,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(format!(
            "Windows could not decrypt the YouTube token: {}",
            std::io::Error::last_os_error()
        ));
    }
    let result = unsafe { std::slice::from_raw_parts(output.data, output.size as usize).to_vec() };
    unsafe { LocalFree(output.data as *mut c_void) };
    Ok(result)
}

#[cfg(not(windows))]
fn protect(_data: &[u8]) -> Result<Vec<u8>, String> {
    Err("Secure YouTube token storage is only available on Windows in this build.".to_string())
}

#[cfg(not(windows))]
fn unprotect(_data: &[u8]) -> Result<Vec<u8>, String> {
    Err("Secure YouTube token storage is only available on Windows in this build.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> PublishRequest {
        PublishRequest {
            video: PathBuf::from("video.mp4"),
            title: "A measured story".into(),
            description: "Narrated by BD-TTS".into(),
            tags: vec!["story".into(), "tts".into()],
            category_id: "22".into(),
            privacy: Privacy::Private,
            publish_at: Some("2026-11-05T18:30:00Z".into()),
            ..PublishRequest::default()
        }
    }

    #[test]
    fn metadata_is_valid_json_with_scheduling() {
        let text = metadata_json(&request()).expect("metadata");
        let value: serde_json::Value = serde_json::from_str(&text).expect("json");
        assert_eq!(value["snippet"]["title"], "A measured story");
        assert_eq!(value["snippet"]["categoryId"], "22");
        assert_eq!(value["status"]["privacyStatus"], "private");
        assert_eq!(value["status"]["publishAt"], "2026-11-05T18:30:00Z");
    }

    #[test]
    fn scheduling_requires_private_and_a_real_shape() {
        let mut value = request();
        value.privacy = Privacy::Public;
        assert!(metadata_json(&value).is_err());
        value.privacy = Privacy::Private;
        value.publish_at = Some("tomorrow".into());
        assert!(metadata_json(&value).is_err());
        value.publish_at = Some("2026-11-05 18:30".into());
        assert!(metadata_json(&value).is_err());
    }

    #[test]
    fn titles_tags_and_categories_are_checked() {
        let mut value = request();
        value.title.clear();
        assert!(metadata_json(&value).is_err());
        value.title = "x".repeat(101);
        assert!(metadata_json(&value).is_err());
        value.title = "ok".into();
        value.category_id = "news".into();
        assert!(metadata_json(&value).is_err());
        value.category_id = "22".into();
        value.tags = vec!["x".repeat(501)];
        assert!(metadata_json(&value).is_err());
    }

    #[test]
    fn base64url_has_no_padding_and_expected_bits() {
        assert_eq!(base64_url(b""), "");
        assert_eq!(base64_url(b"f"), "Zg");
        assert_eq!(base64_url(b"fo"), "Zm8");
        assert_eq!(base64_url(b"foo"), "Zm9v");
        assert!(!base64_url(b"hello world").contains('='));
    }

    #[test]
    fn query_decoding_handles_plus_and_percent() {
        let fields = query_fields("state=a%20b&code=1&empty=");
        assert_eq!(fields.get("state").map(String::as_str), Some("a b"));
        assert_eq!(fields.get("code").map(String::as_str), Some("1"));
    }

    #[test]
    fn approval_cannot_be_bypassed() {
        let events = mpsc::channel().0;
        let error = publish("id", "", &request(), false, &events).unwrap_err();
        assert!(error.contains("approval"));
    }
}
