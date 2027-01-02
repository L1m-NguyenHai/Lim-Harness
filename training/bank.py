"""Small functions for the code tasks: (name, Vietnamese, English, code, input generator, bugs).

A bug is (right piece, wrong piece) in the code. The input generator returns the arguments of one
call; the right code gives the expected result, so no answer is written by hand or by a model.
"""
import random


def words(r, n=6):
    return " ".join(r.choice(["cam", "táo", "nho", "Lê", "xoài", "bưởi", "cam", "Mít", "ổi"]) for _ in range(r.randint(1, n)))


def ints(r, low=-20, high=40, least=1, most=8):
    return [r.randint(low, high) for _ in range(r.randint(least, most))]


F = []


def add(name, vi, en, make, bugs, code):
    F.append({"name": name, "vi": vi, "en": en, "make": make, "bugs": bugs, "code": code.strip("\n") + "\n"})


add("average", "trả về trung bình cộng của danh sách số; danh sách rỗng thì trả về 0", "returns the mean of a list of numbers; 0 for an empty list",
    lambda r: [ints(r, least=0)], [("/ len(numbers)", "/ (len(numbers) + 1)"), ("    if not numbers:\n        return 0\n", "")], '''
def average(numbers):
    if not numbers:
        return 0
    return sum(numbers) / len(numbers)
''')
add("median", "trả về trung vị của danh sách số khác rỗng; số phần tử chẵn thì lấy trung bình hai số giữa", "returns the median of a non-empty list of numbers; the mean of the two middle ones when the count is even",
    lambda r: [ints(r)], [("ordered = sorted(numbers)", "ordered = list(numbers)"), ("ordered[middle - 1] + ordered[middle]", "ordered[middle] + ordered[middle + 1]")], '''
def median(numbers):
    ordered = sorted(numbers)
    middle = len(ordered) // 2
    if len(ordered) % 2:
        return ordered[middle]
    return (ordered[middle - 1] + ordered[middle]) / 2
''')
add("discount_price", "tính giá sau khi giảm percent phần trăm, làm tròn 2 chữ số, không bao giờ âm", "gives the price after a discount of percent per cent, rounded to 2 digits, never negative",
    lambda r: [r.randint(1, 900), r.choice([0, 5, 10, 25, 50, 100, 120])], [("1 - percent / 100", "1 - percent / 10"), ("max(0, value)", "value")], '''
def discount_price(price, percent):
    value = price * (1 - percent / 100)
    return round(max(0, value), 2)
''')
add("is_leap_year", "cho biết một năm có phải năm nhuận dương lịch không", "tells whether a year is a leap year in the Gregorian calendar",
    lambda r: [r.choice([1900, 2000, 2023, 2024, 2100, 2400, r.randint(1, 3000)])], [("year % 100 != 0 or year % 400 == 0", "year % 100 != 0"), ("and (", "or (")], '''
def is_leap_year(year):
    return year % 4 == 0 and (year % 100 != 0 or year % 400 == 0)
''')
add("count_words", "đếm số lần xuất hiện của từng từ, không phân biệt hoa thường", "counts how often each word occurs, ignoring case",
    lambda r: [words(r, 9)], [("text.lower().split()", "text.split()"), ("counts.get(word, 0) + 1", "counts.get(word, 1) + 1")], '''
def count_words(text):
    counts = {}
    for word in text.lower().split():
        counts[word] = counts.get(word, 0) + 1
    return counts
''')
add("slugify", "đổi chữ thường, thay mọi cụm ký tự không phải a-z hay 0-9 bằng một dấu gạch ngang, không để gạch ở hai đầu", "lowercases and replaces each run of characters outside a-z and 0-9 with one hyphen, with none at the ends",
    lambda r: [r.choice(["  Hello, World! ", "A--B", "x", "Version 2.0 (beta)", "__init__", "9 to 5", "C++ & C#"])], [('.strip("-")', ""), ("[^a-z0-9]+", "[^a-z0-9]")], '''
import re


def slugify(text):
    return re.sub(r"[^a-z0-9]+", "-", text.lower()).strip("-")
''')
add("is_palindrome", "cho biết chuỗi có đối xứng không, bỏ qua khoảng trắng và hoa thường", "tells whether a text is a palindrome, ignoring spaces and case",
    lambda r: [r.choice(["Never odd or even", "abc", "", "Aa", "ab ba", "ab cba", "Level", "x y"])], [('.replace(" ", "").lower()', '.replace(" ", "")'), ("clean[::-1]", "clean[::1]")], '''
def is_palindrome(text):
    clean = text.replace(" ", "").lower()
    return clean == clean[::-1]
''')
add("chunk", "chia danh sách thành các nhóm liên tiếp dài size; nhóm cuối có thể ngắn hơn", "splits a list into consecutive groups of size; the last may be shorter",
    lambda r: [ints(r, least=0, most=9), r.randint(1, 4)], [("range(0, len(items), size)", "range(0, len(items) - size, size)"), ("items[start:start + size]", "items[start:size]")], '''
def chunk(items, size):
    return [items[start:start + size] for start in range(0, len(items), size)]
''')
add("unique", "bỏ phần tử trùng, giữ thứ tự xuất hiện đầu tiên", "drops repeated items, keeping the order of their first occurrence",
    lambda r: [ints(r, 0, 5, 0, 9)], [("if item not in result:", "if item in result:"), ("    return result", "    return sorted(result)")], '''
def unique(items):
    result = []
    for item in items:
        if item not in result:
            result.append(item)
    return result
''')
add("celsius_to_fahrenheit", "đổi độ C sang độ F, làm tròn 1 chữ số", "converts Celsius to Fahrenheit, rounded to 1 digit",
    lambda r: [r.randint(-60, 120)], [("* 9 / 5 + 32", "* 5 / 9 + 32"), ("+ 32", "- 32")], '''
def celsius_to_fahrenheit(degrees):
    return round(degrees * 9 / 5 + 32, 1)
''')
add("format_duration", "đổi số giây thành chuỗi giờ:phút:giây, phút và giây luôn có 2 chữ số, ví dụ 3661 thành 1:01:01", "turns seconds into hours:minutes:seconds with two-digit minutes and seconds, e.g. 3661 gives 1:01:01",
    lambda r: [r.choice([0, 59, 60, 3600, 3661, r.randint(0, 90000)])], [("seconds % 3600 // 60", "seconds // 60"), ("{minutes:02}", "{minutes}")], '''
def format_duration(seconds):
    hours = seconds // 3600
    minutes = seconds % 3600 // 60
    return f"{hours}:{minutes:02}:{seconds % 60:02}"
''')
add("clamp", "giữ value trong khoảng từ low đến high", "keeps value between low and high",
    lambda r: [r.randint(-20, 20), r.randint(-10, 0), r.randint(1, 10)], [("max(low, min(value, high))", "min(low, max(value, high))"), ("min(value, high)", "value")], '''
def clamp(value, low, high):
    return max(low, min(value, high))
''')
add("running_total", "trả về danh sách tổng cộng dồn", "returns the list of running totals",
    lambda r: [ints(r, least=0)], [("total += number\n        totals.append(total)", "totals.append(total)\n        total += number"), ("totals.append(total)", "totals.append(number)")], '''
def running_total(numbers):
    total = 0
    totals = []
    for number in numbers:
        total += number
        totals.append(total)
    return totals
''')
add("group_by_first_letter", "gom các từ theo chữ cái đầu viết thường, giữ thứ tự trong mỗi nhóm", "groups words by their first letter in lower case, keeping the order inside each group",
    lambda r: [words(r, 8).split()], [("word[0].lower()", "word[0]"), ("setdefault(key, []).append(word)", "setdefault(key, [word])")], '''
def group_by_first_letter(words):
    groups = {}
    for word in words:
        key = word[0].lower()
        groups.setdefault(key, []).append(word)
    return groups
''')
add("parse_query", "đọc chuỗi a=1&b=2 thành dict; phần không có dấu = thì giá trị là chuỗi rỗng", "reads a string like a=1&b=2 into a dict; a part without = has an empty value",
    lambda r: [r.choice(["a=1&b=2", "", "x", "q=a=b&p=", "a=1&a=2", "k=v"])], [('part.partition("=")', 'part.rpartition("=")'), ("        if part:\n            key", "        if True:\n            key")], '''
def parse_query(query):
    result = {}
    for part in query.split("&"):
        if part:
            key, _, value = part.partition("=")
            result[key] = value
    return result
''')
add("flatten", "trải danh sách lồng nhau mọi cấp thành một danh sách phẳng", "flattens a list nested to any depth",
    lambda r: [r.choice([[1, [2, [3, [4]]]], [], [[]], [[1, 2], 3], [[[5]], [6, [7]]], [1, 2]])], [("result.extend(flatten(item))", "result.extend(item)"), ("result.append(item)", "result.insert(0, item)")], '''
def flatten(items):
    result = []
    for item in items:
        if isinstance(item, list):
            result.extend(flatten(item))
        else:
            result.append(item)
    return result
''')
add("second_largest", "trả về số lớn thứ hai trong các giá trị khác nhau, hoặc None nếu không có", "returns the second largest of the distinct values, or None when there is none",
    lambda r: [ints(r, 0, 9)], [("sorted(set(numbers))", "sorted(numbers)"), ("len(values) < 2", "len(values) < 3")], '''
def second_largest(numbers):
    values = sorted(set(numbers))
    if len(values) < 2:
        return None
    return values[-2]
''')
add("mask_email", "che tên trong email, chỉ giữ ký tự đầu rồi ***, ví dụ lan@vd.vn thành l***@vd.vn", "masks the name in an email, keeping its first character and ***, e.g. lan@vd.vn gives l***@vd.vn",
    lambda r: [r.choice(["lan@vd.vn", "a@b.co", "nguyen.an@example.com", "x1@y.org"])], [("name[:1]", "name[:2]"), ('+ "***@" +', '+ "***" +')], '''
def mask_email(address):
    name, domain = address.split("@")
    return name[:1] + "***@" + domain
''')
add("gcd", "tìm ước chung lớn nhất của hai số nguyên không âm", "finds the greatest common divisor of two non-negative integers",
    lambda r: [r.randint(0, 60), r.randint(0, 60)], [("a, b = b, a % b", "a, b = b, a // b"), ("    return a", "    return b")], '''
def gcd(a, b):
    while b:
        a, b = b, a % b
    return a
''')
add("is_prime", "cho biết một số nguyên có phải số nguyên tố không", "tells whether an integer is prime",
    lambda r: [r.choice([-3, 0, 1, 2, 4, 9, 25, 49, r.randint(2, 200)])], [("number < 2", "number < 1"), ("int(number ** 0.5) + 1", "int(number ** 0.5)")], '''
def is_prime(number):
    if number < 2:
        return False
    for divisor in range(2, int(number ** 0.5) + 1):
        if number % divisor == 0:
            return False
    return True
''')
add("caesar", "dịch mỗi chữ cái a-z đi shift vị trí, vòng lại sau z; ký tự khác giữ nguyên", "moves each letter a-z by shift places, wrapping after z; other characters stay",
    lambda r: [r.choice(["xyz abc", "hello!", "z", "a1b2"]), r.randint(-5, 30)], [("% 26", "% 25"), ('ord(char) - ord("a") + shift', 'ord(char) - ord("a") - shift')], '''
def caesar(text, shift):
    result = ""
    for char in text:
        if "a" <= char <= "z":
            result += chr((ord(char) - ord("a") + shift) % 26 + ord("a"))
        else:
            result += char
    return result
''')
add("merge_sorted", "trộn hai danh sách đã sắp tăng thành một danh sách tăng", "merges two ascending lists into one ascending list",
    lambda r: [sorted(ints(r, least=0)), sorted(ints(r, least=0))], [("result + left[i:] + right[j:]", "result + left[i:]"), ("left[i] <= right[j]", "left[i] >= right[j]")], '''
def merge_sorted(left, right):
    result = []
    i = j = 0
    while i < len(left) and j < len(right):
        if left[i] <= right[j]:
            result.append(left[i])
            i += 1
        else:
            result.append(right[j])
            j += 1
    return result + left[i:] + right[j:]
''')
add("binary_search", "trả về vị trí của target trong danh sách tăng không trùng, hoặc -1", "returns the position of target in an ascending list without repeats, or -1",
    lambda r: [sorted(set(ints(r, 0, 30))), r.randint(0, 30)], [("low = middle + 1", "low = middle + 2"), ("while low <= high:", "while low < high:")], '''
def binary_search(items, target):
    low, high = 0, len(items) - 1
    while low <= high:
        middle = (low + high) // 2
        if items[middle] == target:
            return middle
        if items[middle] < target:
            low = middle + 1
        else:
            high = middle - 1
    return -1
''')
add("compress", "nén các ký tự liền nhau giống nhau thành ký tự kèm số lần, ví dụ aab thành a2b1", "compresses runs of the same character into the character and its count, e.g. aab gives a2b1",
    lambda r: ["".join(r.choice("abc") for _ in range(r.randint(0, 9)))], [("result + previous + str(count) if previous else result", "result"), ("count = 1\n", "count = 0\n")], '''
def compress(text):
    result, previous, count = "", "", 0
    for char in text:
        if char == previous:
            count += 1
        else:
            if previous:
                result += previous + str(count)
            previous = char
            count = 1
    return result + previous + str(count) if previous else result
''')
add("invoice_total", "cộng quantity * price của các dòng rồi cộng thuế tax phần trăm, làm tròn 2 chữ số", "adds quantity * price over the lines, then tax per cent, rounded to 2 digits",
    lambda r: [[{"quantity": r.randint(1, 5), "price": r.randint(1, 90)} for _ in range(r.randint(0, 4))], r.choice([0, 8, 10])], [("1 + tax / 100", "tax / 100"), ('line["quantity"] * line["price"]', 'line["price"]')], '''
def invoice_total(lines, tax):
    subtotal = sum(line["quantity"] * line["price"] for line in lines)
    return round(subtotal * (1 + tax / 100), 2)
''')
add("rotate", "xoay danh sách sang phải steps vị trí; steps có thể lớn hơn độ dài", "rotates a list to the right by steps, which may exceed its length",
    lambda r: [ints(r, least=0), r.randint(0, 12)], [("steps % len(items)", "steps"), ("items[-steps:] + items[:-steps]", "items[steps:] + items[:steps]")], '''
def rotate(items, steps):
    if not items:
        return []
    steps = steps % len(items)
    if steps == 0:
        return list(items)
    return items[-steps:] + items[:-steps]
''')
add("title_case", "viết hoa chữ cái đầu mỗi từ, các chữ còn lại viết thường, các từ cách nhau một dấu cách", "capitalises each word, lowercases the rest, with single spaces between words",
    lambda r: [r.choice(["  nguyễn   văn an", "HELLO world", "", "a", "mIxEd cAsE"])], [("word[:1].upper() + word[1:].lower()", "word[:1].upper() + word[1:]"), ("text.split()", 'text.split(" ")')], '''
def title_case(text):
    return " ".join(word[:1].upper() + word[1:].lower() for word in text.split())
''')
add("grade", "xếp loại điểm: từ 9 là A, từ 7 là B, từ 5 là C, còn lại là D", "grades a score: A from 9, B from 7, C from 5, else D",
    lambda r: [r.choice([0, 4.9, 5, 6.9, 7, 8.9, 9, 10])], [("score >= 9", "score > 9"), ("score >= 5", "score >= 6")], '''
def grade(score):
    if score >= 9:
        return "A"
    if score >= 7:
        return "B"
    if score >= 5:
        return "C"
    return "D"
''')
add("common_items", "trả về các phần tử của left cũng có trong right, không trùng, theo thứ tự trong left", "returns the items of left that are also in right, without repeats, in the order of left",
    lambda r: [ints(r, 0, 6), ints(r, 0, 6)], [("item in right and item not in result", "item in right"), ("item in right and", "item not in right and")], '''
def common_items(left, right):
    result = []
    for item in left:
        if item in right and item not in result:
            result.append(item)
    return result
''')
add("days_in_month", "trả về số ngày của tháng trong năm, có tính năm nhuận", "returns the number of days of a month in a year, with leap years",
    lambda r: [r.choice([1900, 2000, 2023, 2024]), r.choice([2, 2, 4, 7, 8, 11, 12])], [("month in (4, 6, 9, 11)", "month in (4, 6, 8, 11)"), ("return 29 if leap else 28", "return 28")], '''
def days_in_month(year, month):
    if month == 2:
        leap = year % 4 == 0 and (year % 100 != 0 or year % 400 == 0)
        return 29 if leap else 28
    return 30 if month in (4, 6, 9, 11) else 31
''')
add("to_binary", "đổi số nguyên không âm sang chuỗi nhị phân", "turns a non-negative integer into a binary string",
    lambda r: [r.randint(0, 300)], [("digits = str(number % 2) + digits", "digits = digits + str(number % 2)"), ('    if number == 0:\n        return "0"\n', "")], '''
def to_binary(number):
    if number == 0:
        return "0"
    digits = ""
    while number:
        digits = str(number % 2) + digits
        number //= 2
    return digits
''')
add("transpose", "đổi hàng thành cột của một bảng chữ nhật", "swaps the rows and columns of a rectangular table",
    lambda r: [(lambda h, w: [[r.randint(0, 9) for _ in range(w)] for _ in range(h)])(r.randint(1, 4), r.randint(1, 4))], [("range(len(table[0]))", "range(len(table))"), ("row[column] for row in table", "row[0] for row in table")], '''
def transpose(table):
    return [[row[column] for row in table] for column in range(len(table[0]))]
''')
add("top_words", "trả về count từ xuất hiện nhiều nhất; bằng nhau thì xếp theo bảng chữ cái", "returns the count most frequent words; ties in alphabetical order",
    lambda r: [" ".join(r.choice("abcde") for _ in range(r.randint(0, 12))), r.randint(1, 3)], [("(-counts[word], word)", "(counts[word], word)"), ("[:count]", "[:count + 1]")], '''
def top_words(text, count):
    counts = {}
    for word in text.split():
        counts[word] = counts.get(word, 0) + 1
    return sorted(counts, key=lambda word: (-counts[word], word))[:count]
''')
add("validate_password", "trả về danh sách lỗi theo thứ tự: \"short\" nếu dưới 8 ký tự, \"digit\" nếu thiếu số, \"upper\" nếu thiếu chữ hoa", "returns the problems in this order: \"short\" under 8 characters, \"digit\" without a digit, \"upper\" without a capital",
    lambda r: [r.choice(["abc", "abcdefgh", "Abcdefg1", "ABC12345", "1234567", "Abcdefgh", ""])], [("len(password) < 8", "len(password) <= 8"), ("not any(char.isdigit()", "any(char.isdigit()")], '''
def validate_password(password):
    problems = []
    if len(password) < 8:
        problems.append("short")
    if not any(char.isdigit() for char in password):
        problems.append("digit")
    if not any(char.isupper() for char in password):
        problems.append("upper")
    return problems
''')
add("shipping_fee", "phí giao hàng: đơn từ 500 trở lên miễn phí, còn lại 30, cộng 5 cho mỗi kg vượt quá 2 kg (weight nguyên)", "delivery fee: free from 500 up, else 30 plus 5 for each kg above 2 kg (whole weight)",
    lambda r: [r.choice([0, 499, 500, 501, r.randint(1, 900)]), r.randint(0, 9)], [("total >= 500", "total > 500"), ("max(0, weight - 2)", "weight")], '''
def shipping_fee(total, weight):
    if total >= 500:
        return 0
    return 30 + 5 * max(0, weight - 2)
''')
add("balanced", "cho biết các ngoặc (), [], {} trong chuỗi có đóng mở đúng cặp không", "tells whether the brackets (), [], {} in a text are matched",
    lambda r: [r.choice(["(a[b]{c})", "(]", "((", ")", "", "[()]{}", "([)]", "x"])], [("return not stack", "return True"), ("if not stack or stack.pop() != pairs[char]:", "if stack and stack.pop() != pairs[char]:")], '''
def balanced(text):
    pairs = {")": "(", "]": "[", "}": "{"}
    stack = []
    for char in text:
        if char in "([{":
            stack.append(char)
        elif char in pairs:
            if not stack or stack.pop() != pairs[char]:
                return False
    return not stack
''')


def function(item):
    """The function of an item, as Python runs it."""
    space = {}
    exec(item["code"], space)
    return space[item["name"]]


def examples(item, seed, count, bug=None):
    """`count` (arguments, result) pairs; with a bug, at least one shows it."""
    r, right = random.Random(seed), function(item)
    wrong = function({**item, "code": broken(item, bug)}) if bug else None

    def shows(args):
        try:
            return repr(wrong(*args)) != repr(right(*args))
        except Exception:
            return True
    picked, seen = [], set()
    for attempt in range(2000):
        args = item["make"](r)
        # The first one shows the bug; the rest come as they fall.
        if repr(args) in seen or (bug and not picked and not shows(args)):
            continue
        seen.add(repr(args))
        picked.append((args, right(*args)))
        if len(picked) == count or attempt > 400 and picked:
            break
    return picked, bool(bug and picked)


def broken(item, bug):
    good, bad = bug
    assert item["code"].count(good) >= 1, (item["name"], good)
    return item["code"].replace(good, bad, 1)
