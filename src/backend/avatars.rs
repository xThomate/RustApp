//! Profile pictures, fetched one at a time so that a long chat list does not
//! look like scraping to the server.

use super::{Event, Shared, delete_files, media};
use crate::model::is_group;
use crate::store::now;
use anyhow::{Context, Result, bail};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use whatsapp_rust::prelude::*;
use whatsapp_rust::wacore::net::HttpRequest;
use whatsapp_rust::{
    ContactError, ProfilePictureLookup, ProfilePictureRequest, ProfilePictureTarget,
    ProfilePictureType,
};

/// Changes are pushed to us, so this is only a safety net.
const MAX_AGE: i64 = 3 * 24 * 3600;
/// People change who may see their picture, and nobody tells us.
const MAX_AGE_NONE: i64 = 12 * 3600;
const RETRY: Duration = Duration::from_secs(30);
const MAX_TRIES: u8 = 3;
const PAUSE: Duration = Duration::from_millis(200);
const BACK_OFF: Duration = Duration::from_secs(120);

pub async fn run(
    client: Arc<Client>,
    store: Shared,
    tx: mpsc::UnboundedSender<Event>,
    mut online: watch::Receiver<bool>,
    dir: PathBuf,
    mut queue: mpsc::UnboundedReceiver<String>,
) {
    let mut again = None;
    let mut failed = VecDeque::new();
    let mut tries: HashMap<String, u8> = HashMap::new();
    loop {
        let jid = match again.take() {
            Some(jid) => jid,
            None => tokio::select! {
                biased;
                jid = queue.recv() => match jid {
                    Some(jid) => jid,
                    None => return,
                },
                // Only once nothing new is waiting.
                () = tokio::time::sleep(RETRY), if !failed.is_empty() => {
                    failed.pop_front().expect("not empty")
                }
            },
        };
        if online.wait_for(|up| *up).await.is_err() {
            return;
        }
        match fetch(&client, &store, &dir, &jid).await {
            Ok(Some(true)) => {
                let _ = tx.send(Event::AvatarsChanged);
            }
            Ok(Some(false)) => {}
            // Known and recent: no request was made.
            Ok(None) => continue,
            Err(e) => {
                let limited = e.downcast_ref().is_some_and(limited);
                log::warn!("profile picture not loaded: {e:#}");
                if limited {
                    again = Some(jid);
                    tokio::time::sleep(BACK_OFF).await;
                } else {
                    let n = tries.entry(jid.clone()).or_default();
                    *n += 1;
                    if *n < MAX_TRIES {
                        failed.push_back(jid);
                    }
                }
            }
        }
        tokio::time::sleep(PAUSE).await;
    }
}

fn limited(e: &ContactError) -> bool {
    matches!(e, ContactError::Iq(IqError::ServerError { code: 429, .. }))
}

/// `None`: nothing to do. Otherwise whether the picture changed.
async fn fetch(client: &Client, store: &Shared, dir: &Path, jid: &str) -> Result<Option<bool>> {
    let old = store.with(|s| s.avatar(jid))?;
    if let Some((_, path, checked)) = &old {
        let intact = path.is_empty() || Path::new(path).exists();
        let most = if path.is_empty() {
            MAX_AGE_NONE
        } else {
            MAX_AGE
        };
        if intact && now() - checked < most {
            return Ok(None);
        }
    }
    let have = old
        .as_ref()
        .filter(|(_, path, _)| !path.is_empty() && Path::new(path).exists());
    let address: Jid = jid.parse()?;
    // Some people show their picture only to those they share a group with.
    let shared: Option<Jid> = match store.with(|s| s.shared_group(jid))? {
        Some(g) => Some(g.parse()?),
        None => None,
    };
    let ask = async |target| {
        let request = ProfilePictureRequest::new(target, ProfilePictureType::Preview)
            .existing_id(have.map(|(id, _, _)| id.as_str()))
            .common_gid(shared.as_ref());
        client.pictures().lookup(request).await
    };
    let found = if is_group(jid) {
        match ask(ProfilePictureTarget::Group(&address)).await? {
            // Communities look like groups, but are asked about differently.
            ProfilePictureLookup::NotFound | ProfilePictureLookup::NotAuthorized => {
                tokio::time::sleep(PAUSE).await;
                match ask(ProfilePictureTarget::Community(&address)).await {
                    Ok(found) => found,
                    Err(e) if limited(&e) => return Err(e.into()),
                    // An ordinary group, so the first answer stands.
                    Err(_) => ProfilePictureLookup::NotFound,
                }
            }
            found => found,
        }
    } else {
        ask(ProfilePictureTarget::Contact(&address)).await?
    };
    log::debug!("profile picture: found {}", found.found().is_some());
    let (id, path) = match found {
        ProfilePictureLookup::Found(p) => {
            let bytes = get(client, &p.url).await?;
            let small = tokio::task::spawn_blocking(move || media::avatar(&bytes)).await??;
            let name = format!("{jid}-{}", p.id);
            let path = media::file_path(dir, "", &name, "png");
            media::save(&path, &small)?;
            (p.id, path.to_string_lossy().into_owned())
        }
        ProfilePictureLookup::Unchanged => match have {
            Some((id, path, _)) => (id.clone(), path.clone()),
            None => bail!("unchanged, but there is no saved picture"),
        },
        // No picture, or its owner does not share it with us.
        _ => (String::new(), String::new()),
    };
    store.with(|s| s.set_avatar(jid, &id, &path))?;
    let before = old.map(|(_, path, _)| path).unwrap_or_default();
    let changed = before != path;
    if changed && !before.is_empty() {
        delete_files([before]);
    }
    Ok(Some(changed))
}

async fn get(client: &Client, url: &str) -> Result<Vec<u8>> {
    if !trusted(url) {
        bail!("unexpected picture address");
    }
    let reply = client
        .http_client()
        .execute(HttpRequest::get(url))
        .await
        .context("download failed")?;
    if reply.status_code != 200 {
        bail!("the server answered {}", reply.status_code);
    }
    Ok(reply.body)
}

fn trusted(url: &str) -> bool {
    url.strip_prefix("https://")
        .and_then(|r| r.split(['/', '?', '#']).next())
        .is_some_and(|host| host.ends_with(".whatsapp.net"))
}

#[cfg(test)]
mod tests {
    use super::trusted;

    #[test]
    fn pictures_only_come_from_whatsapp() {
        assert!(trusted("https://pps.whatsapp.net/v/t61.jpg?x=1"));
        assert!(!trusted("http://pps.whatsapp.net/a"));
        assert!(!trusted("https://evil.example/.whatsapp.net"));
        assert!(!trusted("https://evil.example?.whatsapp.net"));
        assert!(!trusted("https://a@evil.example#.whatsapp.net"));
    }
}
