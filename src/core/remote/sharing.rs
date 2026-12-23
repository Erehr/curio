//! What this computer shares with the person's other devices, and which devices those are: `sharing.json` beside `app.json`. It is never part of a library, so no backup or copy of one lets a device in.
//! A device proves itself with a secret of which only the hash is kept here.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::api::tokens::hash;
use crate::core::model::{new_uid, now_ms};
use crate::core::remote::tls::Identity;
use crate::core::system::{app_dirs, filesystem, logging, net};

/// The port when none is chosen, beside the API's 41733.
pub(crate) const PORT: u16 = 41735;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How long an invitation is good for.
pub(crate) const INVITE_MS: i64 = 5 * 60 * 1000;
/// Wrong codes before the code ends. The link's secret can't be guessed and stays good.
const TRIES: u32 = 5;
/// A sign-in whose cookie travelled unencrypted ends after this long.
const PLAIN_MS: i64 = 30 * DAY_MS;
/// How exactly a device's last contact is kept.
const SEEN_MS: i64 = 10 * 60 * 1000;
/// How long a change waits for another process's.
const WAIT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Sharing {
    pub(crate) on: bool,
    /// Tells this computer apart from others a device knows; made when sharing is first turned on.
    pub(crate) hub: String,
    /// What the person calls this computer; empty for the name the system has for it.
    pub(crate) name: String,
    pub(crate) port: Option<u16>,
    /// Answers the home network, unencrypted, and not only programs on this computer such as a proxy.
    pub(crate) network: bool,
    /// The address of a proxy or VPN that leads here, when there is one.
    pub(crate) address: String,
    /// Proxies elsewhere whose word on who asks counts, as addresses or ranges (`net::Range`); one on this computer needs no mention.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) proxies: Vec<String>,
    /// Ids of the libraries shared.
    pub(crate) libraries: Vec<String>,
    pub(crate) devices: Vec<Device>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) invite: Option<Invite>,
    /// What other computers with Curio know this one by.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) identity: Option<Identity>,
    /// What a newer Curio wrote.
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Device {
    pub(crate) id: String,
    pub(crate) name: String,
    hash: String,
    pub(crate) added: i64,
    pub(crate) seen: i64,
    /// When the sign-in ends by itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) until: Option<i64>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl Device {
    /// What an address of `plugin`'s pages carries instead of the device's sign-in, which a page mustn't see: it opens that plugin's files in that library and nothing else, for as long as the device is signed in.
    pub(crate) fn page_key(&self, library: &str, plugin: &str) -> String {
        let own = blake3::derive_key("Curio plugin pages on another device", self.hash.as_bytes());
        let key = blake3::keyed_hash(&own, format!("{}\n{plugin}", library.to_lowercase()).as_bytes());
        format!("{}.{}", self.id, &key.to_hex()[..40])
    }
}

/// One device may sign in with this, once: with the secret of the link, or the short code typed by hand.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Invite {
    secret: String,
    /// Empty once it ended.
    code: String,
    pub(crate) until: i64,
    wrong: u32,
}

/// An invitation as shown to the person.
pub(crate) struct Invited {
    secret: String,
    pub(crate) code: String,
    pub(crate) until: i64,
}

impl Invited {
    /// The addresses that sign a device in, in the order of `Sharing::addresses`. The secret comes after the #, so it reaches neither a log nor a proxy; Curio on another computer also takes from it which certificate to expect.
    pub(crate) fn links(&self, s: &Sharing) -> Vec<String> {
        let known = s.fingerprint().map(|f| format!(".{f}")).unwrap_or_default();
        s.addresses().iter().map(|a| format!("{a}/#{}{known}", self.secret)).collect()
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Refused {
    /// Not the code shown, with the tries left.
    Wrong(u32),
    /// There is no invitation, or it or its code has ended.
    Over,
    Failed(String),
}

impl Sharing {
    pub(crate) fn port(&self) -> u16 {
        self.port.unwrap_or(PORT)
    }

    pub(crate) fn shown_name(&self) -> String {
        if self.name.trim().is_empty() { computer_name() } else { self.name.trim().to_string() }
    }

    /// Where other devices find this computer, the address the person gave first and this computer's own last.
    pub(crate) fn addresses(&self) -> Vec<String> {
        let own = self.address.trim().trim_end_matches('/');
        let given = (!own.is_empty()).then(|| own.to_string());
        let network = if self.network { net::own_addresses() } else { vec![] };
        given.into_iter().chain(network.into_iter().map(|ip| format!("http://{ip}:{}", self.port()))).chain([format!("http://127.0.0.1:{}", self.port())]).collect()
    }

    /// The same for Curio on another computer, which can also look it up by its name and so finds it after the network gave it a new address.
    pub(crate) fn addresses_for_apps(&self) -> Vec<String> {
        let name = computer_name();
        let named = (self.network && !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).then(|| format!("http://{}.local:{}", name.to_lowercase(), self.port()));
        self.addresses().into_iter().chain(named).collect()
    }

    /// Whether some process of Curio's with these settings answers on the port.
    pub(crate) fn answered(&self) -> bool {
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(1)).build();
        let hello = agent.get(&format!("http://127.0.0.1:{}/r/v1/hello", self.port())).call().ok().and_then(|r| r.into_string().ok());
        hello.and_then(|t| serde_json::from_str::<Value>(&t).ok()).is_some_and(|v| v["id"] == self.hub.as_str())
    }

    pub(crate) fn fingerprint(&self) -> Option<String> {
        self.identity.as_ref().and_then(Identity::fingerprint)
    }

    pub(crate) fn shares(&self, library: &str) -> bool {
        self.libraries.iter().any(|l| l.eq_ignore_ascii_case(library))
    }

    /// The device this secret belongs to.
    pub(crate) fn device(&self, secret: &str) -> Option<&Device> {
        let h = hash(secret);
        self.devices.iter().find(|d| d.hash == h && d.until.is_none_or(|t| t > now_ms()))
    }

    fn open_invite(&self) -> Option<&Invite> {
        self.invite.as_ref().filter(|i| i.until > now_ms())
    }

    /// Whether a device can sign in now, if only with the link.
    #[cfg(feature = "desktop")]
    pub(crate) fn inviting(&self) -> bool {
        self.open_invite().is_some()
    }

    /// Whether that is so after too many wrong codes.
    #[cfg(feature = "desktop")]
    pub(crate) fn code_over(&self) -> bool {
        self.open_invite().is_some_and(|i| i.code.is_empty())
    }

    /// Whether `given` is worth redeeming: anyone on the network can try, which mustn't write the settings for good.
    pub(crate) fn may_redeem(&self, given: &str) -> bool {
        self.open_invite().is_some_and(|i| !i.code.is_empty() || i.secret == hash(&typed(given)))
    }

    /// The device an address of `plugin`'s pages was made for (`Device::page_key`), while it may still use it.
    pub(crate) fn device_of_page(&self, key: &str, library: &str, plugin: &str) -> Option<&Device> {
        let (id, _) = key.split_once('.')?;
        self.devices.iter().find(|d| d.id == id).filter(|d| self.knows(&d.id) && d.page_key(library, plugin) == key)
    }

    pub(crate) fn knows(&self, device: &str) -> bool {
        self.devices.iter().any(|d| d.id == device && d.until.is_none_or(|t| t > now_ms()))
    }
}

fn computer_name() -> String {
    // an Android phone calls itself "localhost", so the app sets its real name there (`android::native`)
    #[cfg(any(windows, target_os = "android"))]
    let name = std::env::var("COMPUTERNAME").ok();
    #[cfg(all(unix, not(target_os = "android")))]
    let name = {
        let mut buf = [0u8; 256];
        let got = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len() - 1) } == 0;
        got.then(|| String::from_utf8_lossy(&buf[..buf.iter().position(|b| *b == 0).unwrap_or(0)]).trim_end_matches(".local").to_string())
    };
    name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "Curio".into())
}

pub(crate) fn path() -> PathBuf {
    app_dirs::config_dir().join("sharing.json")
}

/// Held by the process that answers other devices, as long as it does.
pub(crate) fn lock_path() -> PathBuf {
    app_dirs::config_dir().join("sharing.lock")
}

fn read() -> Result<Sharing, String> {
    match std::fs::read_to_string(path()) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| format!("sharing.json can't be read: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Sharing::default()),
        Err(e) => Err(format!("sharing.json can't be read: {e}")),
    }
}

/// The settings as saved. A file that can't be read shares nothing.
pub(crate) fn load() -> Sharing {
    read().unwrap_or_else(|e| {
        logging::error(&e);
        Sharing::default()
    })
}

/// Loads, changes and saves the settings with no other process changing them meanwhile; nothing is saved when `f` fails.
pub(crate) fn change<T>(f: impl FnOnce(&mut Sharing) -> Result<T, String>) -> Result<T, String> {
    let _one = filesystem::lock_for_change(&app_dirs::config_dir().join("sharing.json.lock"), WAIT).map_err(|_| "Sharing not changed: another Curio window is still changing it")?;
    let mut s = read().or_else(|e| {
        // kept for the person to look at, as app.json is
        std::fs::rename(path(), path().with_extension("json.damaged")).map(|_| Sharing::default()).map_err(|_| e)
    })?;
    let out = f(&mut s)?;
    if s.on && s.hub.is_empty() {
        s.hub = new_uid();
    }
    if s.on && s.identity.is_none() {
        s.identity = Some(Identity::new()?);
    }
    let text = serde_json::to_vec_pretty(&s).map_err(|e| e.to_string())?;
    filesystem::write_private(&path(), &text).map_err(|e| format!("Sharing not changed: {e}"))?;
    Ok(out)
}

/// The site part of a web address; `https` when the person left that out.
pub(crate) fn clean_address(given: &str) -> Result<String, String> {
    let given = given.trim();
    if given.is_empty() {
        return Ok(String::new());
    }
    let full = if given.contains("://") { given.to_string() } else { format!("https://{given}") };
    match url::Url::parse(&full) {
        Ok(u) if matches!(u.scheme(), "http" | "https") && u.host().is_some() => Ok(u.origin().ascii_serialization()),
        _ => Err(format!("{given} isn't a web address")),
    }
}

/// 244 random bits, from the system.
fn secret() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

/// Lets one more device in for a while; an earlier invitation ends.
pub(crate) fn invite() -> Result<Invited, String> {
    // the low bits of a random UUID are all random
    let code = format!("{:06}", (uuid::Uuid::new_v4().as_u128() & 0xffff_ffff_ffff) % 1_000_000);
    let new = Invited { secret: secret(), code, until: now_ms() + INVITE_MS };
    change(|s| {
        s.invite = Some(Invite { secret: hash(&new.secret), code: hash(&new.code), until: new.until, wrong: 0 });
        Ok(())
    })?;
    Ok(new)
}

/// A code as it is, however its digits were spaced.
fn typed(given: &str) -> String {
    given.split_whitespace().collect()
}

/// Signs a device in with the secret or the code of the open invitation, which ends with it. `plain`: the answer travels unencrypted.
pub(crate) fn redeem(given: &str, name: &str, plain: bool) -> Result<(Device, String), Refused> {
    let given = hash(&typed(given));
    let token = secret();
    let got = change(|s| {
        let Some(open) = s.invite.as_mut().filter(|i| i.until > now_ms()) else {
            s.invite = None;
            return Ok(Err(Refused::Over));
        };
        if given != open.secret && given != open.code {
            open.wrong += 1;
            let left = TRIES.saturating_sub(open.wrong);
            if left == 0 {
                open.code.clear();
            }
            return Ok(Err(if left == 0 { Refused::Over } else { Refused::Wrong(left) }));
        }
        s.invite = None;
        let now = now_ms();
        let name: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
        let device = Device { id: new_uid(), name: if name.trim().is_empty() { "Browser".into() } else { name.trim().into() }, hash: hash(&token), added: now, seen: now, until: plain.then(|| now + PLAIN_MS), ..Default::default() };
        // sign-ins that ended by themselves are of no more use
        s.devices.retain(|d| d.until.is_none_or(|t| t > now));
        s.devices.push(device.clone());
        Ok(Ok(device))
    });
    got.map_err(Refused::Failed)?.map(|d| (d, token))
}

/// Notes a device's contact, when the one noted is older.
pub(crate) fn seen(device: &Device) {
    if now_ms() - device.seen < SEEN_MS {
        return;
    }
    let _ = change(|s| {
        if let Some(d) = s.devices.iter_mut().find(|d| d.id == device.id) {
            d.seen = now_ms();
        }
        Ok(())
    });
}

/// The device's next request is refused, and the router ends what it has open.
pub(crate) fn remove(device: &str) -> Result<(), String> {
    change(|s| {
        s.devices.retain(|d| d.id != device);
        Ok(())
    })
}
