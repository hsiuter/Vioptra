package vioptra;

import android.content.Context;
import android.content.SharedPreferences;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.KeyPairGenerator;
import java.security.KeyStore;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.Base64;

import javax.crypto.Mac;
import javax.crypto.spec.SecretKeySpec;
import javax.net.ssl.KeyManagerFactory;
import javax.net.ssl.SSLContext;

/** The computer this phone trusts: a 32-byte secret that only ever travels as a QR code on its screen. */
final class Pairing {
    private static final String PREFIX = "VIOPTRA1:", KEY = "link";

    final byte[] secret;
    final String computer;

    private Pairing(byte[] secret, String computer) {
        this.secret = secret;
        this.computer = computer;
    }

    /** Returns null unless `code` is VIOPTRA1:secret:computer name. */
    static Pairing read(String code) {
        String[] p = code.startsWith(PREFIX) ? code.substring(PREFIX.length()).split(":", 2) : new String[0];
        if (p.length < 2) {
            return null;
        }
        try {
            byte[] s = Base64.getUrlDecoder().decode(p[0]);
            return s.length == 32 ? new Pairing(s, p[1]) : null;
        } catch (IllegalArgumentException e) {
            return null;
        }
    }

    private static SharedPreferences store(Context c) {
        return c.getSharedPreferences("pairing", Context.MODE_PRIVATE);
    }

    static Pairing load(Context c) {
        return read(store(c).getString("code", ""));
    }

    void save(Context c) {
        store(c).edit().putString("code", PREFIX + Base64.getUrlEncoder().withoutPadding().encodeToString(secret) + ":" + computer).commit();
    }

    /** Lets the computer recognise its phone on the network without giving the secret away. */
    byte[] id() throws GeneralSecurityException {
        MessageDigest d = MessageDigest.getInstance("SHA-256");
        d.update("vioptra id".getBytes(StandardCharsets.US_ASCII));
        return Arrays.copyOf(d.digest(secret), 8);
    }

    /** Shows knowledge of the secret, tied to this very certificate and connection. */
    byte[] proof(String who, byte[] theirs, byte[] ours, byte[] certificate) throws GeneralSecurityException {
        Mac m = Mac.getInstance("HmacSHA256");
        m.init(new SecretKeySpec(secret, "HmacSHA256"));
        m.update(who.getBytes(StandardCharsets.US_ASCII));
        m.update(theirs);
        m.update(ours);
        return m.doFinal(MessageDigest.getInstance("SHA-256").digest(certificate));
    }

    private static KeyStore keys() throws GeneralSecurityException, IOException {
        KeyStore k = KeyStore.getInstance("AndroidKeyStore");
        k.load(null);
        if (!k.containsAlias(KEY)) {
            KeyPairGenerator g = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore");
            g.initialize(new KeyGenParameterSpec.Builder(KEY, KeyProperties.PURPOSE_SIGN)
                    .setDigests(KeyProperties.DIGEST_NONE, KeyProperties.DIGEST_SHA256).build());
            g.generateKeyPair();
        }
        return k;
    }

    static byte[] certificate() throws GeneralSecurityException, IOException {
        return keys().getCertificate(KEY).getEncoded();
    }

    static SSLContext tls() throws GeneralSecurityException, IOException {
        KeyManagerFactory f = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm());
        f.init(keys(), null);
        SSLContext c = SSLContext.getInstance("TLSv1.3");
        c.init(f.getKeyManagers(), null, null);
        return c;
    }
}
