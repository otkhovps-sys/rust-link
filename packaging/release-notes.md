Audio node tương thích **Lavalink v4**, viết bằng Rust, có cache audio cục bộ với dọn dẹp LRU và tự động backup lên OneDrive.

## Có gì mới trong 0.2.4

- **Cache audio mặc định tắt:** node phát mọi bài thẳng từ nguồn và không ghi file audio nào xuống đĩa; tải trước playlist cũng tắt theo. Muốn lưu bài đã phát để lần sau phát ngay, đặt `cache.enabled: true` trong `application.yml` hoặc biến môi trường `RUSTLINK_CACHE_ENABLED=true` (tiện cho Docker).
- **rust-link tự cập nhật:** với `updates.enabled: true` (mặc định), node kiểm tra trang Releases sau khi khởi động và mỗi 24 giờ. Có bản mới thì node tải gói đúng hệ điều hành, kiểm tra SHA-256, chạy thử rồi mới thay file chạy. Bản mới chạy từ lần khởi động lại sau, node không tự khởi động lại giữa chừng. Chỉ file chạy được thay, `application.yml`, `data/`, `bin/` giữ nguyên. Lệnh chạy tay: `rust-link self-update`. Docker không tự cập nhật, hãy kéo image mới.
- **Số liệu Prometheus tại `GET /metrics`:** bật bằng `metrics.enabled: true`. Có số player, số lần load, bài phát từ cache hay phát thẳng, số lần chạy và lỗi của yt-dlp, `TrackException`, khung âm thanh gửi/thiếu, RAM, CPU và dung lượng cache. Cần password như REST, gửi thẳng hoặc dạng `Bearer <password>`.

Các sửa lỗi yt-dlp của 0.2.3 và mọi tính năng của 0.2.2 (đăng nhập Spotify), 0.2.1 (plugin, YouTube Mix thành playlist) và 0.2.0 vẫn giữ nguyên.

## Tải về

| File | Nền tảng | Cách chạy |
|---|---|---|
| `rust-link-{{VERSION}}-linux-x86_64.tar.gz` | Linux x86_64, file chạy tĩnh | giải nén rồi chạy `./rust-link` |
| `rust-link-{{VERSION}}-linux-aarch64.tar.gz` | Linux ARM64, file chạy tĩnh | giải nén rồi chạy `./rust-link` |
| `rust-link-{{VERSION}}-windows-x86_64.zip` | Windows x86_64 | giải nén rồi bấm đúp `start.bat` |
| `*.sha256` | | mã kiểm tra toàn vẹn |

Image Docker: `ghcr.io/otkhovps-sys/rust-link:v{{VERSION}}` (hoặc `:latest`).

## Bắt đầu nhanh

1. Đổi `server.password` trong `application.yml` nằm cạnh file chạy (khuyến nghị cài thêm Deno cho YouTube).
2. Chạy node. Lần đầu node tự tải yt-dlp vào `bin/`, rồi hiện dòng `rust-link is ready to accept connections`.
3. Trong bot, khai báo node Lavalink với host của máy chủ, cổng `2333` và password vừa đặt.

Hướng dẫn đầy đủ nằm trong `HUONG_DAN.md` đi kèm mỗi gói.

## Lưu ý

- Nâng cấp từ 0.2.x: chỉ cần thay file chạy, giữ nguyên thư mục `bin/` và `data/`, các khóa cấu hình mới đều có giá trị mặc định. Từ 0.2.4 trở đi node tự cập nhật, đây là lần cuối phải thay tay.
- `application.yml` của gói cũ có sẵn dòng `cache.enabled: true`: nếu giữ file cũ thì node vẫn lưu cache như trước. Muốn tắt, đổi dòng đó thành `false`.
- Tự cập nhật cần user chạy node có quyền ghi thư mục chứa file chạy. Muốn tắt, thêm `updates: { enabled: false }` vào `application.yml`.
- Đọc playlist Spotify: trên Spotify dashboard, thêm Redirect URI `http://127.0.0.1:8888/callback` cho app, rồi chạy `rust-link spotify-login` trong thư mục có `application.yml`. Playlist của người khác vẫn không đọc được, đó là giới hạn của Spotify. Hướng dẫn chi tiết ở mục 8 của `HUONG_DAN.md`.
- `spotify.json` chứa refresh token của tài khoản Spotify: không chia sẻ file này.
- Không có plugin nào được bật sẵn; node chạy plugin trong thư mục `plugins/` cạnh file chạy (Docker: `/data/plugins`).
- Plugin Python cần Python 3.9+, plugin Node.js cần Node.js 16+ trên máy chủ. Image Docker không có sẵn hai runtime này; `PLUGINS.md` có Dockerfile mẫu để thêm.
- Nâng cấp từ 0.1.x: thay file chạy, giữ nguyên thư mục `data/`. Chỉ mục SQLite tự thêm các bảng mới khi khởi động; các khóa cấu hình mới đều có giá trị mặc định.
- `application.yml` cũ có `sources.ytdlp.path: yt-dlp` vẫn chạy như trước; node gọi `yt-dlp -U` theo lịch. Đổi thành `managed` để node tự quản lý yt-dlp.
- Phần Spotify (kể cả đăng nhập), ghép YouTube cho Spotify/Apple Music/Deezer và live YouTube đã được test với API và yt-dlp giả lập; Deezer và link YouTube Mix đã chạy thử với dịch vụ thật.
