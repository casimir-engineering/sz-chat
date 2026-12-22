// Standalone Android test. Generated pixels only, no capture permissions or network.
import android.media.MediaCodec;
import android.media.MediaFormat;
import android.media.MediaCodecList;
import android.media.MediaCodecInfo;
import java.io.ByteArrayOutputStream;
import java.nio.ByteBuffer;
import java.nio.file.Files;
import java.nio.file.Paths;

public final class CodecProbe {
    static final int W = 640, H = 360;
    static final String AV1 = "video/av01";
    static MediaCodecInfo find(String mime, boolean encode) {
        for (MediaCodecInfo i : new MediaCodecList(MediaCodecList.REGULAR_CODECS).getCodecInfos()) {
            if (!i.isHardwareAccelerated() || i.isAlias() || i.isEncoder() != encode) continue;
            for (String type : i.getSupportedTypes()) if (type.equals(mime)) {
                if (i.getCapabilitiesForType(type).getVideoCapabilities().areSizeAndRateSupported(W, H, 15)) return i;
            }
        }
        return null;
    }
    static byte[] run(MediaCodecInfo info, String mime, byte[] input) throws Exception {
        MediaCodec codec = MediaCodec.createByCodecName(info.getName());
        try {
            MediaFormat fmt = MediaFormat.createVideoFormat(mime, W, H);
            boolean encode = info.isEncoder();
            if (encode) {
                fmt.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible);
                fmt.setInteger(MediaFormat.KEY_BIT_RATE, 480000);
                fmt.setInteger(MediaFormat.KEY_FRAME_RATE, 15);
                fmt.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1);
                fmt.setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0);
            }
            codec.configure(fmt, null, null, encode ? MediaCodec.CONFIGURE_FLAG_ENCODE : 0);
            codec.start();
            int slot = codec.dequeueInputBuffer(1000000);
            codec.getInputBuffer(slot).put(input);
            codec.queueInputBuffer(slot, 0, input.length, 10000, 0);
            slot = codec.dequeueInputBuffer(1000000);
            codec.queueInputBuffer(slot, 0, 0, 76666, MediaCodec.BUFFER_FLAG_END_OF_STREAM);
            ByteArrayOutputStream output = new ByteArrayOutputStream();
            MediaCodec.BufferInfo result = new MediaCodec.BufferInfo();
            for (int i = 0; i < 30; i++) {
                int idx = codec.dequeueOutputBuffer(result, 100000);
                if (idx < 0) continue;
                if (result.size > 0) {
                    ByteBuffer data = codec.getOutputBuffer(idx);
                    byte[] block = new byte[result.size];
                    data.get(block);
                    output.write(block);
                }
                codec.releaseOutputBuffer(idx, false);
                if (result.size > 0 && (result.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0) {
                    if (!encode && (codec.getOutputFormat().getInteger(MediaFormat.KEY_WIDTH) != W ||
                        codec.getOutputFormat().getInteger(MediaFormat.KEY_HEIGHT) < H)) throw new Exception("geometry");
                    return output.toByteArray();
                }
            }
            throw new Exception("no frame");
        } finally {
            codec.release();
        }
    }
    public static void main(String[] args) throws Exception {
        byte[] yuv = new byte[W * H * 3 / 2];
        for (int i = 0; i < yuv.length; i++) yuv[i] = (byte)(i < W * H ? 48 + ((i % W) >> 2) : 128);
        for (String mime : new String[] {AV1, "video/hevc", "video/avc"}) {
            MediaCodecInfo e = find(mime, true), d = find(mime, false);
            System.out.println(mime+" encode="+(e == null ? "none" : e.getName())+" decode="+(d == null ? "none" : d.getName()));
            try {
                byte[] compressed = mime.equals(AV1) ? Files.readAllBytes(Paths.get(args[0])) : null;
                if (e != null) compressed = run(e, mime, yuv);
                if (compressed != null && d != null) {
                    byte[] raw = run(d, mime, compressed);
                    if (raw.length < W*H) throw new Exception("short frame");
                    System.out.println("PASS "+mime+" input="+compressed.length+" output="+raw.length);
                }
            } catch (Exception ex) {
                System.out.println("FAIL "+mime+" "+ex);
            }
        }
    }
}
