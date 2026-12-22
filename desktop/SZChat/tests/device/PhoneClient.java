// Run from app_process with the installed APK on the class path. No app data,
// activity, camera, microphone, projection permission or output device.
import org.telegram.friends.*;
import android.graphics.*;
import android.hardware.HardwareBuffer;
import android.media.ImageReader;
import android.os.*;
import android.util.Size;
import org.json.JSONObject;
import java.io.*;
import java.util.Collections;
import java.util.concurrent.*;
import java.util.concurrent.atomic.*;
import kotlin.Unit;

public final class PhoneClient {
    private final HandlerThread worker = new HandlerThread("SyntheticVideo");
    private final Handler handler;
    private final AtomicReference<CompressedFrame> outgoing = new AtomicReference<>();
    private final AtomicInteger rendered = new AtomicInteger();
    private final AtomicBoolean failed = new AtomicBoolean();
    private volatile DirectCall call;
    private volatile Coding codec;
    private CallDecoder decoder;
    private CallEncoder encoder;
    private VideoFilter producer;
    private ImageReader sink;
    private int tick;
    private volatile boolean paused;
    private int lastRate = 480;

    private PhoneClient() {
        worker.start();
        handler = new Handler(worker.getLooper());
    }

    private void work(Runnable action) throws Exception {
        FutureTask<Void> result = new FutureTask<>(action, null);
        handler.post(result);
        result.get(5, TimeUnit.SECONDS);
    }

    private void initialize(Coding selected) {
        CodecHardware hw = VideoCodecKt.discoverHardware();
        Size size = new Size(640,360);
        sink = ImageReader.newInstance(320,240,ImageFormat.PRIVATE,4,HardwareBuffer.USAGE_GPU_SAMPLED_IMAGE);
        sink.setOnImageAvailableListener(reader -> {
            try (android.media.Image frame = reader.acquireLatestImage()) {
                if (frame != null) rendered.incrementAndGet();
            }
        }, handler);
        decoder = new CallDecoder(handler,hw.getDecoders(), s -> Unit.INSTANCE, () -> Unit.INSTANCE,
                c -> c == codec, c -> { failed.set(true); return Unit.INSTANCE; });
        decoder.attach(sink.getSurface(), null);
        codec = selected;
        encoder = new CallEncoder(handler,Source.Screen,() -> 0,
            frame -> { outgoing.set(frame); return true; },
            () -> { failed.set(true); return Unit.INSTANCE; });
        EncoderFormat spec = new EncoderFormat(codec,hw.getEncoders().get(codec),size);
        producer = new VideoFilter(encoder.start(spec,480,15,false),size,handler,true,
            new FaceMasks(), new FilterStrength(),
            () -> { failed.set(true); return Unit.INSTANCE; });
    }

    private void draw(int i) {
        if (i % 30 == 0) encoder.requestKey();
        Canvas canvas = producer.getInput().lockCanvas(null);
        try {
            canvas.drawColor(Color.rgb(24,105,154));
            Paint paint = new Paint();
            paint.setColor(Color.WHITE);
            paint.setTextSize(36);
            canvas.drawRect(36,42,192,48,paint);
            canvas.drawRect(i%450,150,i%450+75,248,paint);
        } finally {
            producer.getInput().unlockCanvasAndPost(canvas);
        }
    }

    private JSONObject prepare(JSONObject msg) throws Exception {
        String type = msg.getString("type");
        if (type.equals("send_message") || type.equals("send_group_message")) {
            Draft draft = new Draft(msg.getString("text"),Collections.emptyList(),msg.getString("client_token"),
                Collections.emptyList());
            return (type.equals("send_message") ? draft.fields(msg.getString("conversation_id"))
                : GroupModelKt.groupMessage(msg.getString("group_id"),draft)).put("type",type);
        }
        if (type.equals("call_poll") && msg.has("audio") && call != null && call.getPhase() == Phase.Active) {
            if (!msg.getString("call_id").equals(call.getKey().getId())) throw new IOException("Stale call");
            JSONObject fields = CallWireKt.pollFields(call,call.getKey(),false,
                java.util.Base64.getDecoder().decode(msg.getString("audio")));
            msg.put("audio",fields.getString("audio"));
            if (msg.has("encode_test")) {
                Coding selected = "hevc".equals(msg.getString("encode_test")) ? Coding.HEVC : Coding.AVC;
                msg.remove("encode_test");
                if (codec == null) work(() -> initialize(selected));
                int i = tick++;
                if (!paused && i%4 == 0) handler.post(() -> draw(i));
                CompressedFrame frame = outgoing.getAndSet(null);
                if (!paused && frame != null) frame.put(msg);
            }
        }
        return msg;
    }

    private void receive(JSONObject msg) throws Exception {
        JSONObject value = msg.optJSONObject("result");
        if (value == null || !value.has("state") || !value.has("call_id")) return;
        DirectCall previous = call;
        call = CallWireKt.readCall(value, true);
        if (call == null || call.getPhase() != Phase.Active || codec == null) return;
        // Exercise the same pause, rate and keyframe feedback as CallVideo.
        boolean resume = paused;
        paused = value.optBoolean("video_paused");
        if (paused) outgoing.set(null);
        int kbps = value.optInt("video_kbps", lastRate);
        if (kbps > 0 && kbps != lastRate) {
            lastRate = kbps;
            handler.post(() -> encoder.setRate(kbps));
        }
        if (!paused && (resume || value.optBoolean("video_request_idr")))
            handler.post(() -> encoder.requestKey());
        if (previous != null) {
            int blocks = CallWireKt.receivedAudio(value,previous.getKey(),call).size();
            value.put("qa_audio",blocks);
        }
        if (value.has("video") && !value.optString("video").isEmpty()) {
            ReceivedFrame incoming = ReceivedFrame.Companion.from(value,codec);
            if (incoming == null) throw new IOException("Invalid video");
            incoming.checked();
            handler.post(() -> decoder.receive(incoming));
        }
        if (failed.get()) throw new IOException("Hardware codec rejected a frame");
        value.put("qa_rendered",rendered.get());
    }

    public static void main(String[] argv) throws Exception {
        PhoneClient test = new PhoneClient();
        ProcessBuilder pb = new ProcessBuilder("./peer",argv[0]).redirectError(ProcessBuilder.Redirect.INHERIT);
        java.lang.Process child = pb.start();
        try (BufferedReader replies = new BufferedReader(new InputStreamReader(child.getInputStream()));
             BufferedReader commands = new BufferedReader(new InputStreamReader(System.in));
             PrintWriter input = new PrintWriter(child.getOutputStream(),true)) {
            Thread reader = new Thread(() -> {
                try {
                    String line;
                    while ((line = replies.readLine()) != null) {
                        JSONObject frame = new JSONObject(line);
                        test.receive(frame);
                        System.out.println(frame);
                    }
                } catch (Exception problem) {
                    problem.printStackTrace();
                    child.destroy();
                }
            });
            reader.start();
            String line;
            while ((line = commands.readLine()) != null)
                input.println(test.prepare(new JSONObject(line)));
            input.close();
            reader.join(1000);
        } finally {
            child.destroy();
            test.work(() -> {
                if (test.producer != null) test.producer.close();
                if (test.encoder != null) test.encoder.close();
                if (test.decoder != null) test.decoder.close();
                if (test.sink != null) test.sink.close();
            });
            test.worker.quitSafely();
        }
    }
}
