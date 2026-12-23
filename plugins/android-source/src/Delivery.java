package app.shenzhen.source;

import java.io.IOException;
import java.net.HttpRetryException;
import java.util.function.BooleanSupplier;

final class Delivery {
    interface Post { int send(byte[] frame) throws IOException; }
    private static final long[] BACKOFF_MS = {300, 1200};

    // One worker owns the already-sealed bytes for the whole delivery. A lost
    // acknowledgement can be retried safely using the same opaque event ID.
    static boolean send(byte[] frame, BooleanSupplier allowed, Post post) {
        for (int attempt = 0; ; attempt++) {
            if (Thread.currentThread().isInterrupted() || !allowed.getAsBoolean()) return false;
            try {
                int status = post.send(frame);
                if (status != 503) return status == 204;
            } catch (HttpRetryException rejected) {
                if (rejected.responseCode() != 503) return false;
            } catch (IOException transientFailure) {
                // Connection or response interrupted. Retry only within this session.
            }
            if (attempt == BACKOFF_MS.length) return false;
            try { Thread.sleep(BACKOFF_MS[attempt]); }
            catch (InterruptedException stopped) {
                Thread.currentThread().interrupt();
                return false;
            }
        }
    }
}
