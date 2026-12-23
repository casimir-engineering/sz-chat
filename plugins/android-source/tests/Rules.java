package app.shenzhen.source;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.util.concurrent.atomic.AtomicInteger;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Base64;
import java.util.zip.GZIPInputStream;
import javax.crypto.Cipher;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.SecretKeySpec;

/** Local synthetic fixtures. No Android runtime or notification access. */
public final class Rules {
    static void require(boolean value) {
        if (!value) throw new AssertionError();
    }
    public static void main(String[] args) throws Exception {
        long now = System.currentTimeMillis();
        for (String text : new String[] {"", "Your code is 123456", "OTP", "T6G7Q", "１２３４", "١٢٣٤",
                "You have a new message.", "2 new messages", "Tap to view", "•••", "Message content hidden",
                "验证码", "sk-abcdef", "A".repeat(3001), "pass\u200bword"}) require(!Policy.text(text, 3000));
        require(Policy.accepts(now, now, now, now, "Room", "Alice", "Hello", "Alice: Hello"));
        require(Policy.text("On my way!", 3000));
        require(!Policy.accepts(now, now, now, now, "Room", "Alice", "Hello", "New message"));
        require(!Policy.accepts(now, now, now, now - 1, "Room", "Alice", "Hello", "Hello"));
        require(!Policy.accepts(now, now, now, now, "Room", "Code", "Hello", "Hello"));
        require(Policy.accepts(now, now, now - 600000, now - 600000, "Room", "Alice", "Hello", "Hello", true));
        require(!Policy.accepts(now, now, now - 600000, now - 600000, "Room", "Alice", "Hello", "Hello", false));
        require(!Policy.accepts(now, now, now, now - Policy.DAY - 1, "Room", "Alice", "Hello", "Hello", true));
        Policy.Recent seen = new Policy.Recent();
        require(seen.first("example") && !seen.first("example"));
        byte[] key = new byte[32];
        Envelope e = new Envelope(Base64.getUrlEncoder().withoutPadding().encodeToString(key));
        require(e.id("ab", "c").equals(e.id("ab", "c")));
        require(!e.id("ab", "c").equals(e.id("a", "bc")));
        byte[] text = "Synthetic room".getBytes(StandardCharsets.UTF_8);
        byte[] frame = e.seal(text);
        require(!Arrays.equals(frame, e.seal(text)));
        require(Arrays.equals(e.open(frame), text));
        for (int i : new int[]{0, 5, frame.length - 1}) {
            byte[] bad = frame.clone();
            bad[i] ^= 1;
            try { e.open(bad); throw new AssertionError(); }
            catch (java.security.GeneralSecurityException expected) {}
        }
        try { e.open(e.seal(new byte[32769])); throw new AssertionError(); }
        catch (IOException expected) {}
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.DECRYPT_MODE, new SecretKeySpec(key, "AES"), new GCMParameterSpec(128, frame, 4, 12));
        cipher.updateAAD("SZP1".getBytes(StandardCharsets.US_ASCII));
        byte[] bytes = cipher.doFinal(frame, 16, frame.length - 16);
        try (GZIPInputStream in = new GZIPInputStream(new ByteArrayInputStream(bytes))) {
            require(Arrays.equals(text, in.readAllBytes()));
        }
        System.out.println("PASS filter, timing, dedupe and encrypted frame");
        AtomicInteger calls = new AtomicInteger();
        require(Delivery.send(frame, () -> true, sealed -> {
            require(sealed == frame);
            if (calls.incrementAndGet() == 1) throw new IOException();
            return 204;
        }));
        require(calls.get() == 2);
        calls.set(0);
        require(!Delivery.send(frame, () -> calls.get() == 0, sealed -> {
            calls.incrementAndGet();
            return 503;
        }));
        require(calls.get() == 1);
        calls.set(0);
        require(!Delivery.send(frame, () -> true, sealed -> {
            calls.incrementAndGet();
            return 503;
        }));
        require(calls.get() == 3);
        for (int status : new int[]{301, 400, 401, 403, 404, 409, 413}) {
            calls.set(0);
            require(!Delivery.send(frame, () -> true, sealed -> {
                calls.incrementAndGet();
                return status;
            }));
            require(calls.get() == 1);
        }
        Thread cancelled = new Thread(() -> Delivery.send(frame, () -> true, sealed -> {
            calls.incrementAndGet();
            return 503;
        }));
        calls.set(0);
        cancelled.start();
        while (calls.get() == 0) Thread.yield();
        cancelled.interrupt();
        cancelled.join(1000);
        require(!cancelled.isAlive() && calls.get() == 1);
        System.out.println("PASS I/O recovery, cancellation, access loss, bounded retries and permanent statuses");
    }
}
