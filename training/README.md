# Huấn luyện Open Harness 9B

Train thêm Qwen 3.5 9B (Apache-2.0) để dùng công cụ của app và chọn đúng cảm xúc cho nhân vật. Chạy trên 2 card T4 miễn phí của Kaggle. Ý tưởng theo [cách làm Ajax](https://data.pewdiepie.com/how-ajax-was-made): bài tập có đáp án do code tính, model thầy giải ngay trong harness, chỉ học bài giải đúng. Mã ở đây viết mới.

## Chạy

1. Kaggle → **Create → New Notebook → File → Import Notebook**, chọn `open-harness-9b.ipynb`.
2. Cột phải: Accelerator **GPU T4 x2**, Internet **On**.
3. Sửa `STAGE`, rồi **Save Version → Save & Run All (Commit)**. Lần lượt: `try`, `collect`, `train`, `test`.
4. Từ `train` trở đi, hoặc khi chạy tiếp một chặng dang dở: **Add Input → Your Work**, chọn kết quả phiên trước.

Kết quả nằm trong `oh/`: `runs.jsonl` (bài giải của thầy), `lora/`, tệp GGUF và `result.txt`.

## Dữ liệu

- **Thầy:** `qwen3.6:35b`, chạy bằng Ollama ngay trên Kaggle. Không gọi API nào.
- **Bài Code:** 36 hàm Python, mỗi hàm 2 lỗi cài sẵn, ghép thành dự án nhỏ. Các loại: sửa lỗi, thêm hàm, đổi tên, tính từ CSV, tìm trong mã, sửa cấu hình, tạo tệp, và hỏi về tệp không tồn tại.
- **Bài cảm xúc:** 126 tin nhắn, đúng khi câu trả lời kết thúc bằng thẻ hợp với tin nhắn.
- **Đề chấm để riêng:** 9 hàm và 60 tin nhắn không bao giờ vào dữ liệu train. `rows.py` từ chối lượt chạy của đề chấm.
- Mỗi mẫu là một lượt gọi model. Phần app gửi đi không tính vào phần học, chỉ học câu trả lời.

## Giống app đến đâu

`contract.json` do app xuất ra (`src-tauri/src/agent/training.rs`), gồm lời hướng dẫn và mô tả công cụ. `harness.py` viết lại vòng lặp và công cụ của chế độ Code bằng Python. `check_parity.py` chạy cùng các lời gọi qua cả hai và so từng chữ.

Khác app: lệnh chạy bằng PowerShell 7 trên Linux thay cho PowerShell 5.1, mọi bước ghi tệp và chạy lệnh đều được cho phép, chưa có tra web và tệp Word/PDF.

Đổi lời hướng dẫn hoặc công cụ trong app thì xuất lại rồi dựng lại notebook:

```powershell
$env:LIM_TRAINING_CONTRACT = "$PWD\training\contract.json"; cd src-tauri; cargo test --lib export_contract -- --ignored; cd ..
python -X utf8 training/build_notebook.py
```

## Kiểm tra (không cần GPU)

```powershell
python -X utf8 training/check_tasks.py      # bài nào cũng giải được, không làm gì thì không đạt
python -X utf8 training/check_pipeline.py   # sinh dữ liệu với model giả
python -X utf8 training/check_parity.py     # so với app, cần Rust
```
