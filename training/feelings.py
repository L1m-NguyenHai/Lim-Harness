"""Chat messages for the character's feeling tag: message patterns with the tags that fit.

feelings_held.json has 60 other messages, labelled by hand before any model ran. They are only for the
evaluation; no pattern here may say the same thing.
"""
NAMES = ["Lan", "Minh", "Hà", "Tuấn", "chị gái mình", "bạn cùng phòng", "em họ mình", "sếp mình"]
PETS = ["con mèo", "con chó", "chú vẹt", "con thỏ"]
SUBJECTS = ["toán rời rạc", "hệ điều hành", "tiếng Anh", "xác suất", "mạng máy tính", "đồ án"]
ITEMS = ["điện thoại", "xe đạp", "laptop", "đồng hồ", "tai nghe"]
PLACES = ["Đà Lạt", "Huế", "Hội An", "Sa Pa", "Phú Quốc"]
SLOTS = {"name": NAMES, "pet": PETS, "subject": SUBJECTS, "item": ITEMS, "place": PLACES}

TRAIN = [
    (["sad"], ["{pet} nhà mình nuôi sáu năm vừa mất sáng nay.", "Mình trượt môn {subject} lần thứ hai rồi, chán quá.", "Căn nhà cũ của gia đình mình vừa cháy rụi.", "Năm nay mình không về quê ăn Tết được, nhớ nhà quá.",
               "Mình bị công ty cho nghỉ việc hôm nay.", "{name} chuyển đi nơi khác rồi, mình thấy trống trải lắm.", "Mình ốm cả tuần, không ai hỏi thăm.", "Dự án mình làm cả năm vừa bị hủy.", "I failed my {subject} exam and I don't know what to tell my parents.", "My grandmother passed away last night."]),
    (["angry"], ["{name} bị lừa hết tiền tiết kiệm qua một cuộc gọi giả danh công an.", "Có người đánh đập {pet} hoang trước cổng nhà mình.", "Chủ trọ tự ý giữ tiền cọc của mình mà không có lý do gì.", "Đồng nghiệp đổ lỗi cho mình việc nó làm hỏng.",
                 "Cửa hàng bán cho mình {item} hỏng rồi không chịu đổi trả.", "Hàng xóm vứt rác sang sân nhà mình suốt cả tháng.", "Mình thấy một người lớn bắt nạt trẻ con trên xe buýt.", "My landlord stole my deposit and laughed about it.", "Someone hacked my sister and blackmailed her."]),
    (["surprised"], ["Ê, nhà mình vừa đào được một hũ tiền cổ dưới gốc cây!", "Hôm nay có con công đi lạc vào lớp mình.", "{name} giấu cả nhà chuyện đã cưới từ năm ngoái!", "Mình vừa phát hiện hàng xóm là anh em ruột thất lạc của bố mình.", "Trời đang nắng mà tự nhiên có mưa đá to bằng quả trứng!",
                     "Mình gặp đúng thầy hiệu trưởng cũ ở tận bên Nhật, không tin nổi!", "Cái {item} mất từ 5 năm trước tự nhiên nằm trên bàn mình.", "You won't believe it: a deer just walked into our supermarket!", "My teacher turned out to be a famous singer!"]),
    (["happy"], ["Mình vừa được 9,5 điểm môn {subject}!", "Bố mình vừa khỏi bệnh, cả nhà mừng lắm!", "Cảm ơn cậu nhiều nha, nhờ cậu mà mình làm xong bài.", "{name} vừa sinh em bé, mẹ tròn con vuông.", "Cuối cùng code của mình chạy được rồi!", "Mình được nhận vào công ty mơ ước rồi cậu ơi.",
                 "Cảm ơn bạn, câu trả lời rất dễ hiểu.", "Mình chạy xong marathon đầu tiên rồi!", "Thank you so much, that fixed everything!", "I got the job in {place}!", "Hôm nay {pet} đi lạc đã tự tìm về nhà."]),
    (["relaxed"], ["Chiều nay mình tưới cây rồi ngồi hiên nhà, chẳng phải làm gì cả.", "Thi xong rồi, giờ mình chỉ muốn uống trà và ngắm mưa.", "Mình đang ở {place}, ngồi cà phê ngắm núi, yên bình ghê.", "Tối nay mình tắt điện thoại, đọc sách rồi đi ngủ sớm.", "Cuối tuần này mình chỉ nằm nhà nghỉ ngơi thôi.",
                   "Vừa tắm nước ấm xong, nằm nghe tiếng mưa, dễ chịu thật.", "I'm just lying on the beach in {place}, doing nothing.", "Finally a slow Sunday with tea and a book."]),
    (["wave"], ["Ê cậu, lâu rồi không gặp!", "Chào buổi sáng nhé!", "Hello, mình là {name}, lần đầu nói chuyện với cậu.", "Tạm biệt nhé, mai gặp lại.", "Thôi mình đi ngủ đây, bye cậu.", "Hi there!", "Xin chào, cậu tên gì?", "Mình phải đi học rồi, hẹn gặp lại nha.", "Goodbye, see you tomorrow!", "Alo, có ai ở đó không?"]),
    (["nod"], ["Kim cương cứng hơn thép, đúng không?", "Trái Đất quay quanh Mặt Trời, mình nói đúng chứ?", "Theo mình thì nên đọc kỹ hợp đồng trước khi ký, phải không cậu?", "Hà Nội là thủ đô Việt Nam, đúng chứ?", "Mình nghĩ nên khởi động trước khi chạy bộ, đúng không?",
               "2 mũ 10 bằng 1024, chuẩn chưa?", "So a square has four equal sides, right?", "Đội mũ bảo hiểm khi đi xe máy là cần thiết, đúng không cậu?", "Python đếm chỉ số từ 0, mình hiểu đúng chứ?"]),
    (["shake"], ["Mình định vừa lái xe vừa nhắn tin, chắc không sao đâu.", "Sét không bao giờ đánh hai lần một chỗ nên mình đứng đây cho an toàn nhé.", "Mình tính gửi mật khẩu ngân hàng cho {name} qua tin nhắn.", "Sydney là thủ đô của Úc, đúng không?", "Con người chỉ dùng 10% bộ não mà, phải không?",
                 "Mình sẽ tự ngưng thuốc kháng sinh vì thấy đỡ rồi.", "Mình định sạc {item} trong lúc tắm.", "Mình định trộn thuốc tẩy với giấm để chùi nhà vệ sinh cho sạch.", "So 7 times 8 is 54, right?", "I'll look straight at the sun during the eclipse, it's fine."]),
    (["neutral"], ["CPU khác GPU ở điểm nào?", "Viết giúp mình một câu mô tả quán cà phê.", "Giải thích giúp mình địa chỉ IP là gì.", "Dịch câu này sang tiếng Anh: Tôi đang học bài.", "Cách tính diện tích hình thang?", "Gợi ý cho mình ba tên biến để đếm số sinh viên.", "{place} thuộc tỉnh nào?",
                   "Liệt kê các bước nấu cơm bằng nồi điện.", "What does HTTP 404 mean?", "Explain what an index does in a database.", "Từ đồng nghĩa với \"nhanh\" là gì?", "Giải thích đệ quy bằng một ví dụ ngắn."]),
]
PERSONAS = ["", "", "", "Bạn là Linh, một cô bạn vui vẻ, nói chuyện gần gũi và hay động viên.", "Bạn là Kuro, trợ lý điềm tĩnh, nói ngắn gọn và lịch sự.", "Bạn là Mochi, nhân vật tinh nghịch, hay pha trò nhẹ nhàng."]
