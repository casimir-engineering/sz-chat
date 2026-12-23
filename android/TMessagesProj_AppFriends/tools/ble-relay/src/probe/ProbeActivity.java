package probe;

import android.Manifest;
import android.app.Activity;
import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothGatt;
import android.bluetooth.BluetoothGattCallback;
import android.bluetooth.BluetoothGattCharacteristic;
import android.bluetooth.BluetoothGattDescriptor;
import android.bluetooth.BluetoothProfile;
import android.bluetooth.le.ScanCallback;
import android.bluetooth.le.ScanFilter;
import android.bluetooth.le.ScanResult;
import android.bluetooth.le.ScanSettings;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.ParcelUuid;
import android.util.Base64;
import android.util.Log;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Collections;
import java.util.Random;
import java.util.UUID;

public final class ProbeActivity extends Activity {
    private static final String TAG = "MeshProbe";
    private static final UUID SERVICE = UUID.fromString("F47B5E2D-4A9E-4C5A-9B3F-8E1D2C3A4B5C");
    private static final UUID DATA = UUID.fromString("A1B2C3D4-E5F6-4A5B-8C9D-0E1F2A3B4C5D");
    private static final UUID CCCD = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb");
    private final Handler main = new Handler(Looper.getMainLooper());
    private BluetoothGatt gatt;
    private BluetoothGattCharacteristic characteristic;
    private String mode;
    private String runId;
    private long seed;
    private boolean sent;
    private byte[] firstEncrypted;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        mode = getIntent().getStringExtra("mode");
        runId = getIntent().getStringExtra("run");
        if (!"sender".equals(mode) && !"receiver".equals(mode) || runId == null || runId.isEmpty()) {
            log("FAIL missing mode or run id"); finish(); return;
        }
        seed = runId.hashCode() * 0x9e3779b97f4a7c15L;
        if (Build.VERSION.SDK_INT >= 31 && (checkSelfPermission(Manifest.permission.BLUETOOTH_SCAN) != PackageManager.PERMISSION_GRANTED ||
                checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) != PackageManager.PERMISSION_GRANTED)) {
            requestPermissions(new String[]{Manifest.permission.BLUETOOTH_SCAN, Manifest.permission.BLUETOOTH_CONNECT}, 1);
            return;
        }
        connect();
    }

    @Override public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(request, permissions, results);
        if (request == 1 && results.length == 2 && results[0] == PackageManager.PERMISSION_GRANTED && results[1] == PackageManager.PERMISSION_GRANTED) connect();
        else { log("FAIL permissions"); finish(); }
    }

    private void connect() {
        BluetoothAdapter adapter = BluetoothAdapter.getDefaultAdapter();
        if (adapter == null || !adapter.isEnabled() || adapter.getBluetoothLeScanner() == null) { log("FAIL no BLE adapter"); finish(); return; }
        ScanSettings settings = new ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY).build();
        ScanFilter filter = new ScanFilter.Builder().setServiceUuid(new ParcelUuid(SERVICE)).build();
        adapter.getBluetoothLeScanner().startScan(Collections.singletonList(filter), settings, new ScanCallback() {
            @Override public void onScanResult(int type, ScanResult result) {
                if (gatt != null || !result.isConnectable()) return;
                adapter.getBluetoothLeScanner().stopScan(this);
                log("FOUND service target");
                gatt = result.getDevice().connectGatt(ProbeActivity.this, false, callback, BluetoothDevice.TRANSPORT_LE);
            }
            @Override public void onScanFailed(int code) { log("FAIL scan=" + code); }
        });
        log("SCANNING mode=" + mode);
        main.postDelayed(() -> { if (gatt == null) { log("FAIL scan timeout"); finish(); } }, 30000);
    }

    private final BluetoothGattCallback callback = new BluetoothGattCallback() {
        @Override public void onConnectionStateChange(BluetoothGatt link, int status, int state) {
            if (status != BluetoothGatt.GATT_SUCCESS || state != BluetoothProfile.STATE_CONNECTED) { log("FAIL connect status=" + status); return; }
            log("CONNECTED");
            if (!link.requestMtu(517)) link.discoverServices();
        }
        @Override public void onMtuChanged(BluetoothGatt link, int mtu, int status) { link.discoverServices(); }
        @Override public void onServicesDiscovered(BluetoothGatt link, int status) {
            if (status != BluetoothGatt.GATT_SUCCESS) { log("FAIL services=" + status); return; }
            characteristic = link.getService(SERVICE) == null ? null : link.getService(SERVICE).getCharacteristic(DATA);
            if (characteristic == null || characteristic.getDescriptor(CCCD) == null) { log("FAIL characteristic"); return; }
            if (!link.setCharacteristicNotification(characteristic, true)) { log("FAIL notification setup"); return; }
            BluetoothGattDescriptor descriptor = characteristic.getDescriptor(CCCD);
            descriptor.setValue(BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE);
            if (!link.writeDescriptor(descriptor)) { log("FAIL CCCD write"); return; }
        }
        @Override public void onDescriptorWrite(BluetoothGatt link, BluetoothGattDescriptor descriptor, int status) {
            if (status != BluetoothGatt.GATT_SUCCESS || !CCCD.equals(descriptor.getUuid())) { log("FAIL CCCD status=" + status); return; }
            log("READY mode=" + mode);
            if ("sender".equals(mode) && !sent) {
                sent = true;
                firstEncrypted = encryptedFrame(0);
                main.postDelayed(() -> send(firstEncrypted, "ENCRYPTED"), 500);
                main.postDelayed(() -> send(publicFrame(), "PUBLIC"), 3000);
                main.postDelayed(() -> send(firstEncrypted.clone(), "REPLAY"), 5500);
                main.postDelayed(() -> send(encryptedFrame(1), "FRESH_ENCRYPTED"), 8000);
            }
        }
        @Override public void onCharacteristicChanged(BluetoothGatt link, BluetoothGattCharacteristic value) {
            byte[] bytes = value.getValue();
            if (bytes != null) log("RECEIVED:" + Base64.encodeToString(bytes, Base64.NO_WRAP));
        }
    };

    private byte[] encryptedFrame(int variant) {
        byte[] packet = new byte[256];
        packet[0] = 1;
        packet[1] = 0x11;
        packet[2] = 3;
        ByteBuffer.wrap(packet, 3, 8).order(ByteOrder.BIG_ENDIAN).putLong(System.currentTimeMillis());
        packet[11] = 1; // recipient ID is present; encrypted Noise data follows
        packet[12] = 0;
        packet[13] = 56;
        Random random = new Random(seed + variant * 0x5deece66dL);
        byte[] senderId = new byte[8];
        byte[] recipientId = new byte[8];
        byte[] ciphertext = new byte[56];
        random.nextBytes(senderId);
        random.nextBytes(recipientId);
        random.nextBytes(ciphertext);
        System.arraycopy(senderId, 0, packet, 14, senderId.length);
        System.arraycopy(recipientId, 0, packet, 22, recipientId.length);
        System.arraycopy(ciphertext, 0, packet, 30, ciphertext.length);
        Arrays.fill(packet, 86, packet.length, (byte)170); // BitChat's 256-byte block padding
        return packet;
    }

    private byte[] publicFrame() {
        byte[] payload = "public relay probe".getBytes(StandardCharsets.UTF_8);
        byte[] packet = new byte[256];
        packet[0] = 1;
        packet[1] = 0x02; // public chat message
        packet[2] = 3;
        ByteBuffer.wrap(packet, 3, 8).order(ByteOrder.BIG_ENDIAN).putLong(System.currentTimeMillis());
        packet[11] = 2; // signature is present, no recipient ID
        packet[12] = (byte)(payload.length >>> 8);
        packet[13] = (byte)payload.length;
        Random random = new Random(seed ^ 0x6a09e667f3bcc909L);
        byte[] senderId = new byte[8];
        byte[] signature = new byte[64];
        random.nextBytes(senderId);
        random.nextBytes(signature);
        System.arraycopy(senderId, 0, packet, 14, senderId.length);
        System.arraycopy(payload, 0, packet, 22, payload.length);
        System.arraycopy(signature, 0, packet, 22 + payload.length, signature.length);
        int padStart = 22 + payload.length + signature.length;
        Arrays.fill(packet, padStart, packet.length, (byte)(packet.length - padStart));
        return packet;
    }

    private void send(byte[] packet, String name) {
        if (characteristic == null || gatt == null) { log("FAIL sender disconnected stage=" + name); return; }
        characteristic.setWriteType(BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE);
        characteristic.setValue(packet);
        boolean accepted = gatt.writeCharacteristic(characteristic);
        log((accepted ? "SENT_" + name + ":" + Base64.encodeToString(packet, Base64.NO_WRAP)
                : "FAIL write stage=" + name));
    }

    @Override protected void onDestroy() {
        if (gatt != null) { gatt.disconnect(); gatt.close(); gatt = null; }
        super.onDestroy();
    }

    private void log(String value) { Log.i(TAG, "run=" + runId + " " + value); }
}
