// Smoke test for the exact static Opus library bundled by the Rust bridge.
// Use synthesized tones only. No app, network, microphone or device access.
#include <assert.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>

typedef struct OpusEncoder OpusEncoder;
typedef struct OpusDecoder OpusDecoder;
extern OpusEncoder *opus_encoder_create(int32_t, int, int, int *);
extern OpusDecoder *opus_decoder_create(int32_t, int, int *);
extern int32_t opus_encode(OpusEncoder *, const int16_t *, int, unsigned char *, int32_t);
extern int opus_decode(OpusDecoder *, const unsigned char *, int32_t, int16_t *, int, int);
extern void opus_encoder_destroy(OpusEncoder *);
extern void opus_decoder_destroy(OpusDecoder *);

int main(void) {
    enum { rate = 48000, samples = 960, voip = 2048 };
    int status = 0;
    OpusEncoder *encoder = opus_encoder_create(rate, 1, voip, &status);
    assert(encoder && status == 0);
    OpusDecoder *decoder = opus_decoder_create(rate, 1, &status);
    assert(decoder && status == 0);
    int16_t input[samples], output[samples];
    unsigned char packet[512];
    for (int j = 0; j < 50; ++j) {
        for (int i = 0; i < samples; ++i) {
            input[i] = (int16_t)(sin(2 * M_PI * 440 * (i + j * samples) / rate) * 12000);
        }
        int32_t length = opus_encode(encoder, input, samples, packet, sizeof(packet));
        assert(length > 0 && length <= sizeof(packet));
        assert(opus_decode(decoder, packet, length, output, samples, 0) == samples);
        double energy = 0;
        for (int i = 0; i < samples; ++i) energy += (double)output[i] * output[i];
        assert(sqrt(energy / samples) > 1000);
    }
    opus_decoder_destroy(decoder);
    opus_encoder_destroy(encoder);
    puts("Simulator Opus loopback passed, 50 frames of 48 kHz mono PCM16");
}
