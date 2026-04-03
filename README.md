# BLF CAN Sender

BLFファイルを読み込み、記録されたタイムスタンプに従ってCANメッセージを再送信するGUIアプリケーションです。

A GUI application that reads BLF files and replays CAN messages with original timestamp timing.

---

## Features / 機能

- BLFファイルの読み込みと解析 / Load and analyze BLF files
- 最大2チャンネルの同時送信 / Simultaneous transmission on up to 2 channels
- BLFのタイムスタンプに基づいた正確な送信タイミング / Accurate replay timing based on BLF timestamps
- チャンネル選択とマッピング / Channel selection and mapping
- 再生・一時停止・停止 / Play, pause, and stop controls
- プログレスバーによる進捗表示 / Progress bar with real-time status
- Vector XL インターフェース対応 / Vector XL interface support
- Virtualインターフェース（テスト用） / Virtual interface for testing

## Requirements / 必要環境

- **OS**: Windows (Vector XL対応) / Linux
- **Rust**: 1.70+
- **Vector XL Driver** (オプション): Vector CANハードウェアを使用する場合は `vxlapi64.dll` (Windows) または `libvxlapi.so` (Linux) が必要です

  Optional: Required only when using Vector CAN hardware. Install the Vector Driver Setup to get `vxlapi64.dll` (Windows) or `libvxlapi.so` (Linux).

## Build / ビルド

```bash
cargo build --release
```

ビルド成果物は `target/release/blf-can-sender` (Linux) または `target/release/blf-can-sender.exe` (Windows) に生成されます。

The binary will be generated at `target/release/blf-can-sender` (Linux) or `target/release/blf-can-sender.exe` (Windows).

## Usage / 使い方

```bash
cargo run --release
```

または、ビルド済みのバイナリを直接実行してください。

Or run the compiled binary directly.

### 操作手順 / Steps

1. **BLFファイルを開く / Open a BLF file**

   「Browse...」ボタンをクリックし、BLFファイルを選択します。ファイルが読み込まれると、チャンネル数・メッセージ数・記録時間が表示されます。

   Click "Browse..." and select a BLF file. After loading, the number of channels, messages, and recording duration will be displayed.

2. **チャンネルを設定する / Configure channels**

   各BLFチャンネルの「Enable」チェックボックスで送信するチャンネルを選択します（最大2チャンネル）。各チャンネルに対して以下を設定できます：

   Select channels to transmit using the "Enable" checkbox (max 2 channels). For each channel, configure:

   - **Type**: `Vector XL`（実機）または `Virtual`（テスト用）
     / `Vector XL` (real hardware) or `Virtual` (testing)
   - **Channel**: Vector XLのハードウェアチャンネル番号
     / Vector XL hardware channel number
   - **Bitrate**: 125000 / 250000 / 500000 / 1000000 bps

3. **再生する / Start playback**

   「Start」ボタンで送信を開始します。BLFファイルに記録されたタイムスタンプの間隔に合わせてCANメッセージが送信されます。

   Click "Start" to begin transmission. CAN messages will be sent with the same timing intervals as recorded in the BLF file.

   - **Pause**: 一時停止 / Pause playback
   - **Resume**: 再開 / Resume playback
   - **Stop**: 停止 / Stop playback

## Architecture / 構成

```
src/
├── main.rs            - エントリーポイント / Entry point
├── app.rs             - GUI (egui/eframe) / GUI application
├── blf_reader.rs      - BLFファイル解析 / BLF file parser
├── can_interface.rs   - CANインターフェース抽象化 / CAN interface abstraction
├── replay.rs          - 再生エンジン / Replay engine with timing control
└── vector_xl.rs       - Vector XL API バインディング / Vector XL API bindings
```

## Notes / 注意事項

- Vector XLドライバがインストールされていない環境では、Virtualインターフェースのみ利用可能です。
  Without the Vector XL driver installed, only the Virtual interface is available.

- BLFファイルに3チャンネル以上含まれている場合、有効化できるのは2チャンネルまでです。他のチャンネルのメッセージは無視されます。
  If the BLF file contains more than 2 channels, only 2 can be enabled. Messages on other channels will be ignored.

- Bitrateは物理CANバスの設定と一致させてください。
  Ensure the bitrate matches the physical CAN bus configuration.

- Windowsではアプリ実行時にコンソールウィンドウは表示されません。
  On Windows, no console window is shown when running the application.

## License / ライセンス

MIT
