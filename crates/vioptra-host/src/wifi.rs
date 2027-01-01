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

/// The pairing on disk, readable only by this Windows user.
fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("dev.vioptra.desktop").join("phone.key"))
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

pub fn save(key: &Key) -> AnyResult<()> {
    let f = file().ok_or("no settings folder")?;
    std::fs::create_dir_all(f.parent().unwrap_or(&f))?;
    Ok(std::fs::write(f, protect(&key.0, true)?)?)
}

pub fn load() -> Option<Key> {
    let k = protect(&std::fs::read(file()?).ok()?, false).ok()?;
    Some(Key(k.try_into().ok()?))
}

pub fn forget() {
    if let Some(f) = file() {
        let _ = std::fs::remove_file(f);
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    pub addr: SocketAddr,
    pub model: String,
}

/// Asks the network where the paired phone is.
#[derive(Default)]
pub struct Finder {
    sockets: Vec<(Ipv4Addr, UdpSocket)>,
    seen: Option<(Instant, [u8; 8], Found)>,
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

    pub fn look(&mut self, key: &Key, wait: Duration) -> Option<Found> {
        let id = key.id();
        self.refresh();
        self.seen.take_if(|s| s.1 != id || s.0.elapsed() > REMEMBER);
        let ask = [&b"VIOQ"[..], &id].concat();
        let (start, mut buf, mut asked) = (Instant::now(), [0; 256], 0);
        while start.elapsed() < wait {
            // About one broadcast in twenty gets lost, so repeat it.
            if start.elapsed() >= AGAIN * asked {
                asked += 1;
                for (_, s) in &self.sockets {
                    let _ = s.send_to(&ask, (Ipv4Addr::BROADCAST, PORT));
                    if let Some((_, _, f)) = &self.seen {
                        let _ = s.send_to(&ask, (f.addr.ip(), PORT));
                    }
                }
            }
            for (_, s) in &self.sockets {
                while let Ok((n, from)) = s.recv_from(&mut buf) {
                    if let Some(f) = answer(&buf[..n], &id, from) {
                        self.seen = Some((Instant::now(), id, f.clone()));
                        return Some(f);
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        self.seen.as_ref().map(|s| s.2.clone())
    }
}

fn version_answer(buf: &[u8], id: &[u8; 8]) -> Option<String> {
    let v = std::str::from_utf8(buf.strip_prefix(b"VIOW")?.strip_prefix(id)?).ok()?;
    let good = v.len() <= 20 && v.split('.').count() == 3 && v.split('.').all(|n| n.parse::<u16>().is_ok());
    good.then(|| v.into())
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
        if let Some(f) = finder.look(key, Duration::from_millis(500)) {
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
    fn stored_key_comes_back() {
        let hidden = protect(&[9; 32], true).unwrap();
        assert!(!hidden.windows(8).any(|w| w == [9; 8]));
        assert_eq!(protect(&hidden, false).unwrap(), [9; 32]);
    }
}
