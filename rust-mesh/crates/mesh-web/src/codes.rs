//! Codes d'enrôlement du portail (Contrats v5) : génération, TTL, usages, révocation, persistance.
//!
//! Un code = 130 bits aléatoires encodés en 26 caractères base32 Crockford (sans I, L, O, U).
//! Le magasin est un fichier JSON (`authority/portal-codes.json`, 0600) réécrit atomiquement à
//! chaque modification ; toutes les opérations passent par un seul `Mutex` (décrément atomique).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
pub const CODE_LEN: usize = 26;
pub const MAX_ACTIVE_PER_OWNER: usize = 50;
pub const MAX_NOTE: usize = 80;
/// Durées autorisées pour les liens (15 min, 24 h, 7 j).
pub const ALLOWED_TTLS: [u64; 3] = [900, 86_400, 604_800];
pub const QR_TTL: u64 = 600;
const KEEP_AFTER_EXPIRY: u64 = 86_400;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodeEntry {
    /// Identifiant public (révocation, affichage) — distinct du code.
    pub id: String,
    pub code: String,
    /// Identifiant stable du propriétaire (e-mail, sinon utilisateur Keycloak).
    pub owner: String,
    /// Nom affiché / inscrit dans le certificat (utilisateur, sinon e-mail).
    pub owner_name: String,
    pub note: String,
    /// `link` (créé à la main) ou `qr` (code court de la page d'accueil).
    pub kind: String,
    pub created_at: u64,
    pub expires_at: u64,
    pub max_uses: u32,
    pub uses_left: u32,
    #[serde(default)]
    pub revoked: bool,
    /// Le nœud admis avec ce code reçoit le droit d'inviter (rôle `invite`, Contrats v7).
    #[serde(default)]
    pub grant_invite: bool,
}

impl CodeEntry {
    pub fn is_active(&self, now: u64) -> bool {
        !self.revoked && self.uses_left > 0 && self.expires_at > now
    }
}

/// Propriétaire d'un code utilisé : copié dans le certificat du nœud admis.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Redeemed {
    pub id: String,
    pub owner: String,
    pub owner_name: String,
    pub grant_invite: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CodeError {
    /// Code absent, expiré, épuisé ou révoqué : volontairement indistinguable.
    Invalid,
    Limit(&'static str),
    Param(&'static str),
    Io(String),
}

impl std::fmt::Display for CodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CodeError::Invalid => f.write_str("code invalide"),
            CodeError::Limit(s) | CodeError::Param(s) => f.write_str(s),
            CodeError::Io(s) => f.write_str(s),
        }
    }
}

/// Normalise une saisie : majuscules, `O`->`0`, `I`/`L`->`1`. `None` si format invalide.
pub fn normalize_code(s: &str) -> Option<String> {
    let s: String = s
        .trim()
        .chars()
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect();
    (s.len() == CODE_LEN && s.bytes().all(|b| ALPHABET.contains(&b))).then_some(s)
}

fn random_code() -> Result<String, CodeError> {
    let bytes = mesh_core::random_bytes::<17>().map_err(|e| CodeError::Io(e.to_string()))?;
    let mut out = String::with_capacity(CODE_LEN);
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in bytes {
        acc = (acc << 8) | b as u32;
        bits += 8;
        while bits >= 5 && out.len() < CODE_LEN {
            bits -= 5;
            out.push(ALPHABET[((acc >> bits) & 31) as usize] as char);
        }
        acc &= (1 << bits) - 1;
    }
    Ok(out)
}

fn random_id() -> Result<String, CodeError> {
    let b = mesh_core::random_bytes::<6>().map_err(|e| CodeError::Io(e.to_string()))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

pub struct CodeStore {
    path: Option<PathBuf>,
    inner: Mutex<Vec<CodeEntry>>,
}

impl CodeStore {
    /// Magasin en mémoire (tests).
    pub fn in_memory() -> Self {
        Self { path: None, inner: Mutex::new(Vec::new()) }
    }

    pub fn open(path: &Path) -> Self {
        let entries = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<CodeEntry>>(&s).ok())
            .unwrap_or_default();
        Self { path: Some(path.to_path_buf()), inner: Mutex::new(entries) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<CodeEntry>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn persist(&self, v: &[CodeEntry]) -> Result<(), CodeError> {
        let Some(path) = &self.path else { return Ok(()) };
        let io = |e: std::io::Error| CodeError::Io(e.to_string());
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(io)?;
        }
        let tmp = path.with_extension("json.tmp");
        {
            use std::io::Write;
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut f = opts.open(&tmp).map_err(io)?;
            f.write_all(serde_json::to_string_pretty(v).map_err(|e| CodeError::Io(e.to_string()))?.as_bytes()).map_err(io)?;
        }
        std::fs::rename(&tmp, path).map_err(io)
    }

    /// Crée un code. `ttl_secs` et `uses` sont bornés par l'appelant (portail) ; ici : > 0 et <= 10 usages.
    #[allow(clippy::too_many_arguments)]
    pub fn create(
        &self,
        owner: &str,
        owner_name: &str,
        kind: &str,
        ttl_secs: u64,
        uses: u32,
        note: &str,
        now: u64,
    ) -> Result<CodeEntry, CodeError> {
        self.create_with(owner, owner_name, kind, ttl_secs, uses, note, false, now)
    }

    /// Comme `create`, avec `grant_invite` : le nœud admis reçoit le droit d'inviter.
    #[allow(clippy::too_many_arguments)]
    pub fn create_with(
        &self,
        owner: &str,
        owner_name: &str,
        kind: &str,
        ttl_secs: u64,
        uses: u32,
        note: &str,
        grant_invite: bool,
        now: u64,
    ) -> Result<CodeEntry, CodeError> {
        if ttl_secs == 0 || !(1..=10).contains(&uses) {
            return Err(CodeError::Param("durée ou nombre d'usages invalide"));
        }
        let note: String = note.trim().chars().filter(|c| !c.is_control()).take(MAX_NOTE).collect();
        let mut v = self.lock();
        v.retain(|e| e.expires_at.saturating_add(KEEP_AFTER_EXPIRY) > now);
        if v.iter().filter(|e| e.owner == owner && e.is_active(now)).count() >= MAX_ACTIVE_PER_OWNER {
            return Err(CodeError::Limit("trop de liens actifs : révoquez-en avant d'en créer"));
        }
        let e = CodeEntry {
            id: random_id()?,
            code: random_code()?,
            owner: owner.to_string(),
            owner_name: owner_name.to_string(),
            note,
            kind: kind.to_string(),
            created_at: now,
            expires_at: now.saturating_add(ttl_secs),
            max_uses: uses,
            uses_left: uses,
            revoked: false,
            grant_invite,
        };
        v.push(e.clone());
        self.persist(&v)?;
        Ok(e)
    }

    /// Code court de la page d'accueil : réutilise celui de l'utilisateur s'il reste > 2 min, sinon en crée un.
    pub fn current_qr(&self, owner: &str, owner_name: &str, now: u64) -> Result<CodeEntry, CodeError> {
        {
            let v = self.lock();
            if let Some(e) = v.iter().find(|e| e.kind == "qr" && e.owner == owner && e.is_active(now) && e.expires_at > now + 120) {
                return Ok(e.clone());
            }
        }
        self.create(owner, owner_name, "qr", QR_TTL, 1, "QR", now)
    }

    /// Lecture seule : le code existe-t-il et est-il actif ? (sans écriture ni décrément)
    pub fn is_valid_code(&self, code: &str, now: u64) -> bool {
        let Some(code) = normalize_code(code) else { return false };
        self.lock().iter().any(|e| e.code == code && e.is_active(now))
    }

    /// Consomme un usage (atomique). Toute raison de refus -> `Invalid`.
    pub fn redeem(&self, code: &str, now: u64) -> Result<Redeemed, CodeError> {
        let code = normalize_code(code).ok_or(CodeError::Invalid)?;
        let mut v = self.lock();
        let e = v.iter_mut().find(|e| e.code == code).ok_or(CodeError::Invalid)?;
        if !e.is_active(now) {
            return Err(CodeError::Invalid);
        }
        e.uses_left -= 1;
        let r = Redeemed { id: e.id.clone(), owner: e.owner.clone(), owner_name: e.owner_name.clone(), grant_invite: e.grant_invite };
        self.persist(&v)?;
        Ok(r)
    }

    /// Rend un usage (admission échouée après décrément).
    pub fn refund(&self, id: &str) {
        let mut v = self.lock();
        if let Some(e) = v.iter_mut().find(|e| e.id == id) {
            e.uses_left = (e.uses_left + 1).min(e.max_uses);
            let _ = self.persist(&v);
        }
    }

    /// Codes actifs de type `link` (tous si `owner` est `None`).
    pub fn list(&self, owner: Option<&str>, now: u64) -> Vec<CodeEntry> {
        let mut out: Vec<CodeEntry> = self
            .lock()
            .iter()
            .filter(|e| e.kind == "link" && e.is_active(now) && owner.is_none_or(|o| e.owner == o || e.owner_name == o))
            .cloned()
            .collect();
        out.sort_by_key(|e| std::cmp::Reverse(e.created_at));
        out
    }

    /// Révoque ; seul le propriétaire ou un admin (`owner = None`). Vrai si un code actif a été révoqué.
    pub fn revoke(&self, id: &str, owner: Option<&str>) -> bool {
        let mut v = self.lock();
        let Some(e) = v.iter_mut().find(|e| e.id == id && owner.is_none_or(|o| e.owner == o || e.owner_name == o)) else { return false };
        if e.revoked {
            return false;
        }
        e.revoked = true;
        let _ = self.persist(&v);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const T: u64 = 1_000_000;

    fn mk(s: &CodeStore, uses: u32, ttl: u64) -> CodeEntry {
        s.create("alice@x", "alice", "link", ttl, uses, "n", T).unwrap()
    }

    #[test]
    fn format_et_entropie() {
        let s = CodeStore::in_memory();
        let a = mk(&s, 1, 900);
        let b = mk(&s, 1, 900);
        assert_ne!(a.code, b.code);
        assert_eq!(a.code.len(), CODE_LEN);
        assert!(a.code.bytes().all(|c| ALPHABET.contains(&c)));
        assert!(!a.code.contains(['I', 'L', 'O', 'U']));
        assert_eq!(normalize_code(&a.code.to_lowercase()), Some(a.code.clone()));
        assert_eq!(normalize_code("short"), None);
        assert_eq!(normalize_code(&"U".repeat(26)), None);
    }

    #[test]
    fn ttl_et_usages() {
        let s = CodeStore::in_memory();
        let c = mk(&s, 2, 900);
        assert!(s.redeem(&c.code, T + 10).is_ok());
        assert!(s.redeem(&c.code, T + 11).is_ok());
        assert_eq!(s.redeem(&c.code, T + 12), Err(CodeError::Invalid)); // épuisé
        let d = mk(&s, 5, 900);
        assert_eq!(s.redeem(&d.code, T + 900), Err(CodeError::Invalid)); // expiré pile au TTL
        assert!(s.redeem(&d.code, T + 899).is_ok());
        assert_eq!(s.redeem("inconnu", T), Err(CodeError::Invalid));
        assert!(s.create("a", "a", "link", 900, 0, "", T).is_err());
        assert!(s.create("a", "a", "link", 900, 11, "", T).is_err());
        assert!(s.create("a", "a", "link", 0, 1, "", T).is_err());
    }

    #[test]
    fn revocation_et_remboursement() {
        let s = CodeStore::in_memory();
        let c = mk(&s, 1, 900);
        assert!(!s.revoke(&c.id, Some("bob@x")), "autre utilisateur");
        assert!(s.revoke(&c.id, Some("alice@x")));
        assert_eq!(s.redeem(&c.code, T), Err(CodeError::Invalid));
        assert!(s.list(None, T).is_empty());
        let d = mk(&s, 1, 900);
        let r = s.redeem(&d.code, T).unwrap();
        assert_eq!(r.owner, "alice@x");
        s.refund(&r.id);
        assert!(s.redeem(&d.code, T).is_ok());
        assert!(s.revoke(&d.id, None), "admin");
    }

    #[test]
    fn concurrence_pas_de_sur_consommation() {
        let s = Arc::new(CodeStore::in_memory());
        let c = mk(&s, 3, 900);
        let ok = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let hs: Vec<_> = (0..64)
            .map(|_| {
                let (s, ok, code) = (s.clone(), ok.clone(), c.code.clone());
                std::thread::spawn(move || {
                    if s.redeem(&code, T).is_ok() {
                        ok.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        assert_eq!(ok.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    #[test]
    fn qr_reutilise_puis_renouvele() {
        let s = CodeStore::in_memory();
        let a = s.current_qr("alice@x", "alice", T).unwrap();
        assert_eq!(s.current_qr("alice@x", "alice", T + 60).unwrap().code, a.code);
        assert_ne!(s.current_qr("bob@x", "bob", T).unwrap().code, a.code);
        // bientôt expiré (< 2 min) ou consommé -> nouveau code
        assert_ne!(s.current_qr("alice@x", "alice", T + 500).unwrap().code, a.code);
        let b = s.current_qr("alice@x", "alice", T + 1000).unwrap();
        s.redeem(&b.code, T + 1000).unwrap();
        assert_ne!(s.current_qr("alice@x", "alice", T + 1001).unwrap().code, b.code);
        // les codes QR ne sont pas listés
        assert!(s.list(None, T + 1001).is_empty());
    }

    #[test]
    fn persistance_et_plafond() {
        let p = std::env::temp_dir().join(format!("mesh-web-codes-{}.json", mesh_core::NodeId::random().unwrap().short()));
        let s = CodeStore::open(&p);
        let c = mk(&s, 1, 900);
        let s2 = CodeStore::open(&p);
        assert_eq!(s2.list(None, T).len(), 1);
        assert!(s2.redeem(&c.code, T).is_ok());
        assert_eq!(CodeStore::open(&p).redeem(&c.code, T), Err(CodeError::Invalid));
        let _ = std::fs::remove_file(&p);
        let s = CodeStore::in_memory();
        for _ in 0..MAX_ACTIVE_PER_OWNER {
            mk(&s, 1, 900);
        }
        assert!(matches!(s.create("alice@x", "alice", "link", 900, 1, "", T), Err(CodeError::Limit(_))));
    }
}
