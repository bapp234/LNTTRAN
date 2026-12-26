<p align="center">
  <img src="rust-screen-translator/assets/lnttran_256.png" width="96" alt="LNTTRAN Logo" />
</p>

<h1 align="center">LNTTRAN — Series LNT</h1>

<p align="center">
  <b>Phần mềm Windows dịch phụ đề & vùng màn hình Real-Time bằng Rust (PP-OCRv5 ONNX + Gemini Vision tùy chọn)</b><br/>
  Không cooldown • Đa font chữ • Giữ đúng bố cục nhiều dòng • Tàng hình trước bộ chụp màn hình • Siêu nhẹ (~77 MB RAM)
</p>

---

## Tính năng nổi bật

- **Đọc chuẩn đa font phim / anime / chữ xám mờ:** Tích hợp sẵn **PP-OCRv5 English Mobile ONNX** (chạy 100% local, 0đ, 0 cooldown, ~200ms/câu) — đọc chuẩn kể cả phụ đề xám mờ viền dày (kiểu Muse Asia) và tự bỏ qua đồng hồ thanh player (`6:00`, `21:57`).
- **Tùy chọn Gemini Vision API:** Hỗ trợ nhập trực tiếp API Key ngay trong app nếu muốn dịch AI ngữ cảnh phim tự nhiên (chuyển đổi 1 click).
- **2 Chế độ hiển thị:**
  - **Phụ đề phim (1 khối mượt):** Tự ghép câu 2 dòng thành 1 câu hoàn chỉnh rồi dịch mượt.
  - **Giữ đúng bố cục (Đa dòng):** Xếp từng dòng bản dịch đúng tọa độ `(x, y, w, h)` của dòng gốc (kiểu Google Lens).
- **Tàng hình trước bộ chụp màn hình (`WDA_EXCLUDEFROMCAPTURE`):** Đặt phụ đề Việt đè trực tiếp lên phụ đề gốc (kể cả bật nền **Che cứng**) mà app vẫn đọc sạch chữ gốc bên dưới.
- **Giao diện siêu gọn 3 trạng thái + Decor nền:**
  - Bảng cài đặt mini (chỉnh **Tắt nền 0% / Mờ tối / Che cứng**, độ mờ, màu chữ, cỡ chữ, viền đậm rạp).
  - **Nút tròn nhỏ treo nổi (`● LNTTRAN | ⚙`)** đặt ở bất kỳ góc nào của màn hình.
  - **Ẩn hẳn vào Khay Hệ Thống (System Tray)**.
- **Dịch 0 cooldown + Fuzzy Cache:** Đua song song 2 server dịch + tự nhớ bản dịch (tua lại hiện trong **0ms**).

---

## Tải về & Chạy ngay (Windows 10/11 64-bit)

1. Vào mục **[Releases](../../releases/latest)** tải file **`LNTTRAN-v1.0.0-win64.zip`**.
2. Giải nén ra bất kỳ thư mục nào → chạy **`LNTTRAN.exe`** *(đã đóng gói sẵn bộ model PP-OCRv5 ~12 MB, không cần cài thêm .NET hay Python)*.
3. Kéo khung xanh bao quanh vùng phụ đề gốc → kéo khung sub Việt tới vị trí mong muốn → bấm **`▶ BẮT ĐẦU DỊCH REAL-TIME (Alt+S)`**.

### Phím tắt toàn cục
| Phím tắt | Chức năng |
| :--- | :--- |
| `Alt + S` | Bật / Tắt dịch real-time |
| `Alt + R` | Khóa / Mở khóa kéo chỉnh khung quét OCR |
| `Alt + L` | Khóa / Mở khóa kéo vị trí sub Việt (khi khóa có thể click xuyên qua) |
| `Alt + D` | Ẩn / Hiện nhanh khung phụ đề |

### Mẹo khi dịch Game
- Bật chế độ **Borderless Windowed (Toàn màn hình không viền)** hoặc **Windowed** trong cài đặt game để LNTTRAN hiển thị đè lên mượt mà và **an toàn 100% với Anti-Cheat** (chế độ Exclusive Fullscreen của DirectX chặn toàn bộ cửa sổ bên ngoài).

---

## Cấu trúc mã nguồn

- `rust-screen-translator/` — Ứng dụng chính **LNTTRAN** viết bằng Rust + Win32/GDI+ + `rapidocr-core` (PP-OCRv5 ONNX).
- `extension/` & `helper/` — Bản Chrome Extension MV3 + WinRT OCR Helper (bản thử nghiệm trước đó).

### Tự build từ mã nguồn
```powershell
cd rust-screen-translator
cargo build --release
# Output: target\release\LNTTRAN.exe (lần chạy đầu sẽ tự tải bộ model PP-OCRv5 ~12MB)
```
