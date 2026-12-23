package app.shenzhen.source;

import java.io.ByteArrayOutputStream;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.SecureRandom;
import java.util.Arrays;
import java.util.Base64;
import java.util.zip.GZIPOutputStream;
import java.io.IOException;
import javax.crypto.Cipher;
import javax.crypto.Mac;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.SecretKeySpec;

final class Envelope {
    private static final byte[] MARK = {'S','Z','P','1'};
    private static final SecureRandom RANDOM = new SecureRandom();
    private final byte[] key;
    private final byte[] ids;

    Envelope(String text) throws GeneralSecurityException {
        if (!text.matches("[A-Za-z0-9_-]{43}")) throw new IllegalArgumentException();
        key = Base64.getUrlDecoder().decode(text);
        if (!Base64.getUrlEncoder().withoutPadding().encodeToString(key).equals(text)) throw new IllegalArgumentException();
        Mac mac = Mac.getInstance("HmacSHA256");
        mac.init(new SecretKeySpec(key, "HmacSHA256"));
        ids = mac.doFinal("SZP1 notification IDs".getBytes(StandardCharsets.US_ASCII));
    }

    String id(String... parts) throws GeneralSecurityException {
        Mac mac = Mac.getInstance("HmacSHA256");
        mac.init(new SecretKeySpec(ids, "HmacSHA256"));
        for (String part : parts) {
            byte[] bytes = part.getBytes(StandardCharsets.UTF_8);
            mac.update((byte)(bytes.length >>> 8));
            mac.update((byte)bytes.length);
            mac.update(bytes);
        }
        StringBuilder result = new StringBuilder(64);
        for (byte b : mac.doFinal()) {
            result.append(Character.forDigit((b & 255) >>> 4, 16));
            result.append(Character.forDigit(b & 15, 16));
        }
        return result.toString();
    }

    byte[] seal(byte[] json) throws GeneralSecurityException, IOException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        try (GZIPOutputStream gzip = new GZIPOutputStream(bytes)) { gzip.write(json); }
        byte[] nonce = new byte[12];
        RANDOM.nextBytes(nonce);
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.ENCRYPT_MODE, new SecretKeySpec(key, "AES"), new GCMParameterSpec(128, nonce));
        cipher.updateAAD(MARK);
        byte[] encrypted = cipher.doFinal(bytes.toByteArray());
        ByteArrayOutputStream body = new ByteArrayOutputStream();
        body.write(MARK);
        body.write(nonce);
        body.write(encrypted);
        return body.toByteArray();
    }

    void erase() { Arrays.fill(key, (byte)0); Arrays.fill(ids, (byte)0); }
}
