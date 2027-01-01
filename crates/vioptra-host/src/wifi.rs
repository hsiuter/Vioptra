//! Reaches the phone app over the local network: finds it, proves both ends know the pairing secret
//! and hands back an encrypted connection. The protocol is described in android/app LinkService.
use crate::AnyResult;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ring::rand::{SecureRandom, SystemRandom};
use ring::{digest, hmac};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, IpAddr, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use std::io::{Error, Read, Result, Write};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB};

const PORT: u16 = 48129;
/// The phone reports twice a second; longer silence means it is gone.
const SILENCE: Duration = Duration::from_millis(2500);
/// A phone may miss a few searches while its Wi-Fi naps.
const REMEMBER: Duration = Duration::from_secs(8);

const AGAIN: Duration = Duration::from_millis(120);

/// The pairing secret. Whoever has it can use the phone's camera.
#[derive(Clone, PartialEq)]
pub struct Key([u8; 32]);

impl Key {
    pub fn new() -> AnyResult<Self> {
        let mut k = [0; 32];
        SystemRandom::new().fill(&mut k).map_err(|_| "no random numbers")?;
        Ok(Self(k))
    }

    /// What the QR code says.
    pub fn code(&self) -> String {
        let name = std::env::var("COMPUTERNAME").unwrap_or_default();
        let name: String = name.chars().filter(|c| c.is_ascii_graphic()).collect();
        format!("VIOPTRA1:{}:{name}", URL_SAFE_NO_PAD.encode(self.0))
    }

    fn id(&self) -> [u8; 8] {
        let d = digest::digest(&digest::SHA256, &[b"vioptra id", &self.0[..]].concat());
        std::array::from_fn(|i| d.as_ref()[i])
    }

    fn proof(&self, who: &str, nonces: &[u8], certificate: &[u8]) -> (hmac::Key, Vec<u8>) {
        let print = digest::digest(&digest::SHA256, certificate);
        (hmac::Key::new(hmac::HMAC_SHA256, &self.0), [who.as_bytes(), nonces, print.as_ref()].concat())
    }
}

/// A phone that scanned a code of this computer.
#[derive(Clone, PartialEq)]
pub struct Paired {
    pub key: Key,
    /// Its model; empty for a pairing made before 0.4.0 until the phone is found.
    pub name: String,
}

/// The pairings on disk, readable only by this Windows user. The second is from before 0.4.0.
fn files() -> Option<[PathBuf; 2]> {
    let dir = PathBuf::from(std::env::var_os("APPDATA")?).join("dev.vioptra.desktop");
    Some([dir.join("phones.key"), dir.join("phone.key")])
}

fn write(list: &[Paired]) -> String {
    list.iter().map(|p| format!("{} {}\n", URL_SAFE_NO_PAD.encode(p.key.0), p.name.replace('\n', " "))).collect()
}

fn read(text: &str) -> Vec<Paired> {
    let one = |l: &str| {
        let (key, name) = l.split_once(' ')?;
        Some(Paired { key: Key(URL_SAFE_NO_PAD.decode(key).ok()?.try_into().ok()?), name: name.into() })
    };
    text.lines().filter_map(one).collect()
}

/// Adds a pairing in front. It replaces an earlier one with the same model, which is most likely the
/// same phone scanning again; that makes the phone forget the earlier one.
pub fn add(list: &mut Vec<Paired>, new: Paired) {
    list.retain(|p| !same_model(&p.name, &new.name));
    list.insert(0, new);
}

/// ADB and the phone app spell a model differently, such as "Pixel-9" and "Pixel 9".
pub fn same_model(a: &str, b: &str) -> bool {
    let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    plain(a) == plain(b)
}

fn protect(data: &[u8], on: bool) -> AnyResult<Vec<u8>> {
    let from = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() };
    let mut to = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if on {
            CryptProtectData(&from, None, None, None, None, 0, &mut to)?;
        } else {
            CryptUnprotectData(&from, None, None, None, None, 0, &mut to)?;
        }
        let v = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(to.pbData.cast())));
        Ok(v)
    }
}

pub fn save(list: &[Paired]) -> AnyResult<()> {
    let [file, _] = files().ok_or("no settings folder")?;
    std::fs::create_dir_all(file.parent().unwrap_or(&file))?;
    Ok(std::fs::write(file, protect(write(list).as_bytes(), true)?)?)
}

pub fn load() -> Vec<Paired> {
    let Some([file, old]) = files() else { return vec![] };
    let open = |f| protect(&std::fs::read(f).ok()?, false).ok();
    if file.exists() {
        return open(file).map(|t| read(&String::from_utf8_lossy(&t))).unwrap_or_default();
    }
    let key = open(old).and_then(|k| Some(Key(k.try_into().ok()?)));
    key.map(|key| Paired { key, name: String::new() }).into_iter().collect()
}

/// Deletes the file of earlier versions, once someone unpairs.
pub fn forget_old() {
    if let Some([_, old]) = files() {
        let _ = std::fs::remove_file(old);
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    pub addr: SocketAddr,
    pub model: String,
}

/// Asks the network where the paired phones are.
#[derive(Default)]
pub struct Finder {
    sockets: Vec<(Ipv4Addr, UdpSocket)>,
    seen: HashMap<[u8; 8], (Instant, Found)>,
}

fn answer(buf: &[u8], id: &[u8; 8], from: SocketAddr) -> Option<Found> {
    let rest = buf.strip_prefix(b"VIOA")?.strip_prefix(id)?;
    let (port, model) = rest.split_first_chunk::<2>()?;
    let model = String::from_utf8_lossy(model).into_owned();
    Some(Found { addr: SocketAddr::new(from.ip(), u16::from_be_bytes(*port)), model })
}

impl Finder {
    /// Opens one socket per network, as a broadcast only leaves through one of them.
    fn refresh(&mut self) {
        let host = std::env::var("COMPUTERNAME").unwrap_or_default();
        let mut own: Vec<Ipv4Addr> = (host.as_str(), 0).to_socket_addrs().into_iter().flatten()
            .filter_map(|a| if let SocketAddr::V4(a) = a { Some(*a.ip()) } else { None })
            .filter(|a| !a.is_loopback())
            .collect();
        own.sort();
        if own.iter().ne(self.sockets.iter().map(|s| &s.0)) {
            self.sockets = own.into_iter().filter_map(|a| {
                let s = UdpSocket::bind((a, 0)).ok()?;
                s.set_broadcast(true).ok()?;
                s.set_nonblocking(true).ok()?;
                Some((a, s))
            }).collect();
        }
    }

    /// The phone with each key, if it answers. Returns as soon as all have.
    pub fn look(&mut self, keys: &[Key], wait: Duration) -> Vec<Option<Found>> {
        let ids: Vec<_> = keys.iter().map(Key::id).collect();
        self.refresh();
        self.seen.retain(|id, s| ids.contains(id) && s.0.elapsed() <= REMEMBER);
        let (start, mut buf, mut asked, mut answered) = (Instant::now(), [0; 256], 0, vec![false; ids.len()]);
        while start.elapsed() < wait && answered.contains(&false) {
            // About one broadcast in twenty gets lost, so repeat it.
            if start.elapsed() >= AGAIN * asked {
                asked += 1;
                for (id, _) in ids.iter().zip(&answered).filter(|a| !a.1) {
                    let ask = [&b"VIOQ"[..], id].concat();
                    for (_, s) in &self.sockets {
                        let _ = s.send_to(&ask, (Ipv4Addr::BROADCAST, PORT));
                        if let Some((_, f)) = self.seen.get(id) {
                            let _ = s.send_to(&ask, (f.addr.ip(), PORT));
                        }
                    }
                }
            }
            for (_, s) in &self.sockets {
                while let Ok((n, from)) = s.recv_from(&mut buf) {
                    for (i, id) in ids.iter().enumerate() {
                        if let Some(f) = answer(&buf[..n], id, from) {
                            self.seen.insert(*id, (Instant::now(), f));
                            answered[i] = true;
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        ids.iter().map(|id| self.seen.get(id).map(|s| s.1.clone())).collect()
    }
}

fn version_answer(buf: &[u8], id: &[u8; 8]) -> Option<String> {
    let v = std::str::from_utf8(buf.strip_prefix(b"VIOW")?.strip_prefix(id)?).ok()?;
    is_version(v).then(|| v.into())
}

pub fn is_version(v: &str) -> bool {
    v.len() <= 20 && v.split('.').count() == 3 && v.split('.').all(|n| n.parse::<u16>().is_ok())
}

/// The version of the phone app, or None if it stays silent as it did before 0.3.0.
pub fn app_version(addr: SocketAddr, key: &Key) -> Option<String> {
    let (id, mut buf) = (key.id(), [0; 64]);
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((addr.ip(), PORT)).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(400))).ok()?;
    (0..8).find_map(|_| {
        s.send(&[&b"VIOV"[..], &id].concat()).ok()?;
        let n = s.recv(&mut buf).ok()?;
        version_answer(&buf[..n], &id)
    })
}

/// Accepts any certificate, because the proofs in `connect` are bound to it; the phone must still
/// show that it owns the certificate.
#[derive(Debug)]
struct ProvenLater(Arc<CryptoProvider>);

impl ServerCertVerifier for ProvenLater {
    fn verify_server_cert(
        &self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.3 only".into()))
    }
    fn verify_tls13_signature(
        &self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

pub type Link = StreamOwned<ClientConnection, TcpStream>;

/// Connects and returns only if the other end is the paired phone.
pub fn connect(addr: SocketAddr, key: &Key) -> Result<Link> {
    let mut sock = TcpStream::connect_timeout(&addr, SILENCE)?;
    sock.set_nodelay(true)?;
    sock.set_read_timeout(Some(SILENCE))?;
    sock.set_write_timeout(Some(SILENCE))?;
    #[allow(deprecated)] // it lacks post-quantum key exchange; the alternative needs a C toolchain to build
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13]).map_err(Error::other)?
        .dangerous().with_custom_certificate_verifier(Arc::new(ProvenLater(provider)))
        .with_no_client_auth();
    let name = ServerName::IpAddress(IpAddr::from(addr.ip()));
    let mut tls = ClientConnection::new(Arc::new(config), name).map_err(Error::other)?;
    while tls.is_handshaking() {
        tls.complete_io(&mut sock)?;
    }
    let cert = tls.peer_certificates().and_then(|c| c.first()).ok_or(Error::other("the phone sent no certificate"))?.to_vec();
    let mut link = StreamOwned::new(tls, sock);
    authenticate(&mut link, key, &cert)?;
    Ok(link)
}

fn authenticate(link: &mut (impl Read + Write), key: &Key, cert: &[u8]) -> Result<()> {
    let mut nonces = [0; 64];
    SystemRandom::new().fill(&mut nonces[..32]).map_err(|_| Error::other("no random numbers"))?;
    link.write_all(&nonces[..32])?;
    link.flush()?;
    link.read_exact(&mut nonces[32..])?;
    let mut theirs = [0; 32];
    link.read_exact(&mut theirs)?;
    let (k, said) = key.proof("phone", &nonces, cert);
    hmac::verify(&k, &said, &theirs).map_err(|_| Error::other("this is not the paired phone"))?;
    let (k, said) = key.proof("pc", &nonces, cert);
    link.write_all(hmac::sign(&k, &said).as_ref())?;
    link.flush()
}

/// Waits until a phone that scanned `key` answers and proves it; None when `go` says stop.
pub fn pair(key: &Key, go: impl Fn() -> bool) -> Option<Found> {
    let mut finder = Finder::default();
    while go() {
        if let Some(f) = finder.look(std::slice::from_ref(key), Duration::from_millis(500)).remove(0) {
            if connect(f.addr, key).is_ok() {
                return Some(f);
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays the phone in `authenticate`.
    struct Phone {
        key: Key,
        cert: Vec<u8>,
        said: Vec<u8>,
        reply: Vec<u8>,
    }

    impl Write for Phone {
        fn write(&mut self, b: &[u8]) -> Result<usize> {
            self.said.extend(b);
            if self.said.len() == 32 {
                let nonces = [&self.said[..], &[7; 32]].concat();
                let (k, m) = self.key.proof("phone", &nonces, &self.cert);
                self.reply = [&[7; 32][..], hmac::sign(&k, &m).as_ref()].concat();
            }
            Ok(b.len())
        }
        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }

    impl Read for Phone {
        fn read(&mut self, b: &mut [u8]) -> Result<usize> {
            let n = b.len().min(self.reply.len());
            b[..n].copy_from_slice(&self.reply[..n]);
            self.reply.drain(..n);
            Ok(n)
        }
    }

    fn meet(phone_key: u8, phone_cert: &[u8]) -> (Result<()>, usize) {
        let mut p = Phone { key: Key([phone_key; 32]), cert: phone_cert.to_vec(), said: vec![], reply: vec![] };
        (authenticate(&mut p, &Key([1; 32]), b"seen certificate"), p.said.len())
    }

    #[test]
    fn only_the_paired_phone_is_accepted() {
        assert!(meet(1, b"seen certificate").0.is_ok());
        // Someone else, or someone in the middle passing on the real phone's proof, gets no proof back.
        for (r, sent) in [meet(2, b"seen certificate"), meet(1, b"another certificate")] {
            assert!(r.is_err());
            assert_eq!(sent, 32);
        }
    }

    #[test]
    fn answers_are_parsed() {
        let from = "192.0.2.5:9".parse().unwrap();
        let id = [3; 8];
        let ok = [&b"VIOA"[..], &id, &[0xBC, 0x01], b"SM-1"].concat();
        assert_eq!(answer(&ok, &id, from), Some(Found { addr: "192.0.2.5:48129".parse().unwrap(), model: "SM-1".into() }));
        assert_eq!(answer(&ok, &[4; 8], from), None);
        assert_eq!(answer(&ok[..13], &id, from), None);
    }

    #[test]
    fn versions_are_parsed() {
        let say = |v: &str| version_answer(&[&b"VIOW"[..], &[3; 8], v.as_bytes()].concat(), &[3; 8]);
        assert_eq!(say("0.3.0").as_deref(), Some("0.3.0"));
        assert!(["", "0.3", "0.3.0 x", "0.3.x", "1.2.3.4"].iter().all(|v| say(v).is_none()));
        assert_eq!(version_answer(b"VIOWxxxxxxxx0.3.0", &[3; 8]), None);
    }

    #[test]
    fn pairings_are_kept_and_replaced() {
        let p = |n: u8, name: &str| Paired { key: Key([n; 32]), name: name.into() };
        let mut l = vec![p(1, "")];
        add(&mut l, p(2, "Pixel 9"));
        add(&mut l, p(3, "SM-S9160"));
        add(&mut l, p(4, "pixel-9"));
        assert!(l == [p(4, "pixel-9"), p(3, "SM-S9160"), p(1, "")]);
        assert!(read(&write(&l)) == l);
        assert!(read("x y\nnonsense\n").is_empty());
    }

    #[test]
    fn stored_key_comes_back() {
        let hidden = protect(&[9; 32], true).unwrap();
        assert!(!hidden.windows(8).any(|w| w == [9; 8]));
        assert_eq!(protect(&hidden, false).unwrap(), [9; 32]);
    }
}
