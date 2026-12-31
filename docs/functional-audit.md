# Luma Rust 0.1.7 so với Electron 0.1.6

Mốc đối chiếu là tag `v0.1.6` (`0378fbf`) và mã Rust trong thư mục làm việc tại thời điểm rà soát. Mục tiêu là giữ giao diện Rust tiếng Anh và khôi phục các thao tác cần thiết để quản lý, mở và theo dõi game.

## Ba việc nên xử lý trước khi phát hành

### 1. Tách kiểm tra cập nhật khỏi cài đặt

Trong [view.rs](../native/src/view.rs#L28), menu luôn ghi **Check for updates**. [window.rs](../native/src/window.rs#L399) gọi cùng một hàm cho mục này và nút trạng thái cập nhật. Trong [updater.rs](../native/src/updater.rs#L271), hành động phụ thuộc vào trạng thái. Khi đã có gói hợp lệ, bấm kiểm tra có thể dẫn tới xác minh rồi chạy NSIS với `/S` nếu ứng dụng rảnh. Khi đang tải, cùng thao tác lại yêu cầu hủy. Bản chạy ngoài thư mục cài đặt có thể hiện mục này dù updater bị tắt.

**Tiêu chí đạt** — Tách lệnh kiểm tra, tải, hủy và cài. Chỉ lệnh **Install and restart** được phép gọi bộ cài. Kiểm thử cả trường hợp trạng thái đổi khi menu đang mở, gói đã lưu từ phiên trước và bản chạy rời.

### 2. Giúp người nâng cấp tìm lại game

[library.rs](../native/src/library.rs#L158) loại game ẩn trước khi tạo danh sách giao diện. [profile.rs](../native/src/profile.rs#L136) dùng chung danh sách bỏ qua cho quét tự động và thủ công. Bản Electron cho phép chọn lại game đã loại khi quét thủ công. Thêm lại đúng đường dẫn của game ẩn trong Rust có thể báo trùng dù tìm kiếm không thấy.

**Tiêu chí đạt** — Đưa game ẩn vào mô hình dữ liệu, lọc ở giao diện. Thêm **Hidden**, **Unhide** và khả năng khôi phục mục bị bỏ qua khi duyệt kết quả quét. Giữ ID, ảnh, nhóm, yêu thích và giờ chơi của bản ghi cũ. Kiểm tra sau khi mở lại ứng dụng.

### 3. Giữ ảnh thủ công và báo rõ bản ghi lỗi

Electron dùng `storeImage` để sao chép ảnh vào hồ sơ. [profile.rs](../native/src/profile.rs#L193) lưu URL trỏ tới tệp người dùng vừa chọn. Nếu dọn Downloads, ảnh mới có thể biến mất và Luma hiển thị ảnh dự phòng. Ngoài ra, [library.rs](../native/src/library.rs#L165) bỏ qua bản ghi không giải mã được hoặc trùng ID mà không báo số lượng.

**Tiêu chí đạt** — Sao chép ảnh mới vào vùng lưu riêng, xác thực trước khi đổi liên kết. Giữ ảnh trước nếu ghi thất bại. Thử di chuyển tệp gốc rồi mở lại. Báo số mục không đọc được, giữ nguyên JSON gốc và cho phép xem lý do.

## Đối chiếu chức năng

| Nhóm | Rust hiện tại | Phần còn thiếu hoặc khác Electron |
|---|---|---|
| Thư viện | Hàng game, lưới, chi tiết, tìm tên và chữ viết tắt, Favorites, lọc Steam/Epic/Local | Thiếu Recent, Hidden, lọc theo nhóm và ngày chơi gần nhất. Có đọc tên nhóm. Sắp theo lần chơi khi nạp thư viện, chưa cập nhật thứ tự ngay sau phiên chơi. |
| Quản lý game | Thêm EXE/LNK, phát hiện đường dẫn trùng, mở thư mục game | Thiếu đổi tên, chỉnh nhóm, ẩn/hiện, bỏ khỏi thư viện và gỡ cài đặt. Cần tách rõ hai thao tác cuối. |
| Steam và Epic | Đọc manifest, đối chiếu ID, cập nhật đường dẫn khi game chuyển chỗ, giữ bản ghi thiếu file | Quét hiện chỉ cập nhật trạng thái cho mục mới hoặc đổi đường dẫn. Xóa rồi cài lại cùng vị trí có thể khiến Installed/Missing sai đến khi mở lại. |
| Game cục bộ | Duyệt thư mục đã lưu, nhận diện một số tên EXE | Thiếu chọn thư mục, chọn ổ đĩa, quét sâu, tìm thư mục launcher phổ biến, nhận diện theo engine và đối chiếu danh mục Discord. Quét local giới hạn sâu 3 cấp và 1.500 thư mục. |
| Duyệt kết quả | F5 chạy nền và nhập trực tiếp | Thiếu tiến độ chi tiết, hủy, đánh dấu kết quả chưa chắc chắn, chọn từng game, ghi nhớ thư mục và khôi phục mục bỏ qua. |
| Tự động phát hiện | Đọc auto/liveDiscovery và theo dõi thay đổi thư mục | Theo dõi tối đa 63 đường dẫn, không theo dõi cây con. Thêm game sâu trong thư mục có sẵn có thể không kích hoạt quét. Thiếu giao diện quản lý các nguồn này. |
| Play | Steam, Epic, EXE/LNK, logic riêng cho Silver Palace và Azur Promilia, hủy chờ bằng nút đang khởi chạy | Đọc launcher/watch/direct cũ nhưng chưa có cách chọn, sửa hoặc đặt lại. Chưa có Stop và Force quit có xác nhận. Nút Running chưa thực hiện thao tác. |
| Thời gian chơi | Theo dõi tiến trình hoặc trạng thái Steam, ghi định kỳ, thử lại khi ghi lỗi, thu xuống khay và trở về | Cần thử thực tế launcher chuyển tiến trình, game đang chạy sẵn, hủy chờ, thoát Luma khi đang chơi. Kết thúc theo dõi không đồng nghĩa đóng game. |
| Ảnh tự động | Đọc ảnh cục bộ, cache Steam, nguồn Steam trực tuyến và SteamGridDB tùy chọn. Ưu tiên ảnh thủ công riêng cho từng loại | Thiếu Find artwork chủ động, nguồn chuyên biệt HoYoPlay/Yostar và ảnh từ danh mục Discord. Nên cho tải lại từng loại khi ảnh sai. |
| Ảnh thủ công | Đổi cover và background, đọc logo cũ | Thiếu chọn logo, đồng bộ hai ảnh theo syncArt và lưu bản sao như Electron. |
| Settings | Menu có Scan libraries và Check for updates. Đọc một số tùy chọn từ settings.json | Thiếu chỉnh và lưu chuyển động, logo tự nhận diện, chế độ đóng, quét tự động, theo dõi thư mục, chạy cùng Windows. Thiếu thiết lập lần đầu, About và hướng dẫn phím. |
| Cửa sổ và điều khiển | Chuột, bàn phím, khay hệ thống, hỏi khi đóng hoặc áp dụng lựa chọn cũ | Thiếu ghi nhớ lựa chọn mới, khôi phục vị trí/kích thước cửa sổ, toàn màn hình F11 và tay cầm. |
| Đa phương tiện | Ảnh tĩnh, chuyển động giao diện, tiếng Anh | Chưa có video nền MP4/WebM, âm thanh thao tác và tùy chọn tiếng Việt. Có thể tiếp tục hoãn theo định hướng hiện tại. |
| Cập nhật và cài đặt | Kiểm tra tự động/thủ công, tải, hủy, xác minh, cài qua NSIS. Có kịch bản nâng cấp 0.1.6 | Cần xử lý mục 1, phân biệt lỗi mạng, dung lượng, xác minh và cài đặt. Chạy lại nâng cấp thực trước phát hành. |
| Hồ sơ | Đọc lại JSON trước khi sửa, sao lưu trước lần ghi đầu với thư viện đã có, ghi qua tệp tạm, giữ trường lạ | Cần áp dụng cùng nguyên tắc cho settings.json khi thêm chức năng chỉnh cài đặt. Kiểm tra hồ sơ cũ có welcome=true vì hiện giá trị này chặn quét tự động và theo dõi. |

## Ba game cần kiểm tra riêng

| Game | Điều cần xác nhận trên máy thật |
|---|---|
| Silver Palace | Nhận diện SilverPalaceClient.exe, lấy ảnh từ launcher, theo dõi đúng client sau khi launcher mở. |
| Wuthering Waves | Thử cả EXE ngoài và Client-Win64-Shipping.exe nằm sâu dưới Wuthering Waves Game. Kiểm tra không tạo hai mục. ID Steam 3513350 chỉ dùng tìm ảnh cho bản local. |
| Bayonetta | Có thể thêm Bayonetta.exe thủ công và tìm ảnh theo ID 460790 khi tên khớp. EXE này chưa nằm trong danh sách tự nhận diện local. Thử cả bản Steam và bản local đã đổi tên. |

## Thứ tự triển khai đề xuất

1. **An toàn khi nâng cấp** — Xử lý ba vấn đề đầu báo cáo. Dùng hồ sơ thử có game ẩn, mục bỏ qua, ảnh tùy chỉnh, trường lạ và giờ chơi. So sánh dữ liệu trước và sau mỗi thao tác.
2. **Quản lý thư viện** — Thêm Rename, Collection, Recent, Remove from library có xác nhận. Không xóa thư mục game. Cập nhật trạng thái cài đặt khi quét lại.
3. **Settings và quét** — Làm bộ ghi cài đặt trước, tiếp theo là chọn thư mục, xem trước, nhập có chọn lọc, quét tự động và theo dõi thư mục con. Chỉ mở rộng nhận diện sau khi có bước duyệt.
4. **Khởi chạy** — Thêm Launch settings và sửa đường dẫn bị mất. Xác minh phiên chơi với ba game trên. Thêm đóng game bình thường trước, chỉ cho buộc đóng khi xác định đúng tiến trình và có xác nhận.
5. **Hoàn thiện** — Tìm lại ảnh, logo, đồng bộ ảnh, F11, nhớ cửa sổ, khởi động cùng Windows. Ưu tiên mở trình quản lý gỡ cài đặt của cửa hàng hoặc Windows nếu cần hỗ trợ uninstall.

## Căn cứ và giới hạn kiểm tra

- Electron tại tag trên gồm `src/main/main.cjs`, `services/`, `providers/` và `src/renderer/scripts/`. Ví dụ đọc mã cũ bằng `git show v0.1.6:src/main/main.cjs`.
- Rust gồm [discovery](../native/src/discovery.rs#L217), [watcher](../native/src/discovery.rs#L453), [playback](../native/src/playback.rs#L178), [downloads](../native/src/downloads.rs#L398), [artwork](../native/src/artwork.rs), [installer](../native/installer.nsi) và [kiểm tra nâng cấp](../native/tests/upgrade.ps1).
- Đã chạy `cargo test --release --locked -p luma-native --manifest-path native/Cargo.toml`. Có 51 test đạt, 0 lỗi, 4 bỏ qua gồm 3 test mạng và 1 test thư viện lớn.
- Đây là đối chiếu mã và test tự động. Chưa chạy song song hai ứng dụng, mở game thật, thử tải trực tuyến hoặc cài/gỡ NSIS trong lần rà soát này.
