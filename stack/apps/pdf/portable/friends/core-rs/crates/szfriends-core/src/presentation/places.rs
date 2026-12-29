//! Written addresses and coordinates in running text, in the scripts people write here, by rules alone: no network, no
//! model, no list of streets. Better nothing than something wrong, so a street needs its number, and a bare name
//! ("Coco Park") is never one. What others do was looked at (Android's FindAddress, JioNLP); nothing is taken from them.

use serde_json::{json, Value};

use super::segments::next_link;

/// Where a place stands in the text, in bytes, and its coordinates if it is written as these.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub start: usize,
    pub end: usize,
    pub at: Option<(f64, f64)>,
}

/// The places in `text`, in order, none inside `links`.
pub fn find(text: &str, links: &[(usize, usize)]) -> Vec<Place> {
    let mut found = Vec::new();
    // Every one has a number, but for a crossing (路口) or a building in a named region.
    if !text.chars().any(|c| c.is_numeric() || is_han(c)) {
        return found;
    }
    coordinates(text, &mut found);
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    if chars.iter().any(|(_, c)| is_han(*c)) {
        japanese(text, &chars, &mut found);
        chinese(text, &chars, &mut found);
    }
    let words = words(text);
    let mut i = 0;
    while i < words.len() {
        match street(text, &words, i) {
            Some((from, to)) => {
                found.push(Place { start: words[from].start, end: words[to - 1].end, at: None });
                i = to;
            }
            None => i += 1,
        }
    }
    found.sort_by_key(|place| (place.start, usize::MAX - place.end));
    let mut last = 0;
    found.retain(|place| {
        let free = place.start >= last && !links.iter().any(|(from, to)| place.start < *to && *from < place.end);
        if free {
            last = place.end;
        }
        free
    });
    found
}

// Coordinates.

/// Two decimals as map apps copy them ("22.543096, 114.057865"), with fewer digits only beside ° or N and E, or
/// degrees, minutes and seconds.
fn coordinates(text: &str, found: &mut Vec<Place>) {
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let starts = bytes[at].is_ascii_digit() || (bytes[at] == b'-' && bytes.get(at + 1).is_some_and(u8::is_ascii_digit));
        if !starts || text[..at].chars().last().is_some_and(|c| c.is_alphanumeric() || matches!(c, '.' | ',' | '-' | '+' | '$' | '€' | '£' | '¥' | '/')) {
            at += 1;
            continue;
        }
        let pair = || {
            let (lat, mid) = half(text, at, ['N', 'S'])?;
            let gap: usize = text[mid..].chars().take_while(|c| matches!(c, ' ' | ',' | '，')).map(char::len_utf8).sum();
            let between = &text[mid..mid + gap];
            let (lon, end) = half(text, mid + gap, ['E', 'W'])?;
            let comma = between.contains([',', '，']);
            // Not two of a list, nor two small numbers like any other.
            let whole = |half: &Half| if half.value.abs() >= 100.0 { 3 } else { 1 + usize::from(half.value.abs() >= 10.0) };
            let list = text[..at].trim_end_matches([' ', '-']).strip_suffix([',', '，']).is_some_and(|rest| rest.ends_with(|c: char| c.is_ascii_digit()))
                || text[end..].strip_prefix([',', '，']).is_some_and(|rest| rest.trim_start_matches([' ', '-']).starts_with(|c: char| c.is_ascii_digit()));
            let sure = lat.marked && lon.marked || comma && !list && lat.decimals >= 5 && lon.decimals >= 5 && whole(&lat) + whole(&lon) >= 3;
            let alone = !text[end..].starts_with(|c: char| c.is_alphanumeric() || matches!(c, '%' | '€' | '$'))
                && !text[end..].strip_prefix(['.', ',']).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
            (sure && alone && !between.is_empty() && lat.value.abs() <= 90.0 && lon.value.abs() <= 180.0).then_some((lat.value, lon.value, end))
        };
        match pair() {
            Some((lat, lon, end)) => {
                found.push(Place { start: at, end, at: Some((lat, lon)) });
                at = end;
            }
            None => at += 1 + bytes[at + 1..].iter().take_while(|b| b.is_ascii_digit() || **b == b'.').count(),
        }
    }
}

struct Half {
    value: f64,
    decimals: usize,
    marked: bool,
}

fn half(text: &str, start: usize, sides: [char; 2]) -> Option<(Half, usize)> {
    let rest = &text[start..];
    let length = rest.char_indices().find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || *c == '-' && *i == 0)).map_or(rest.len(), |(i, _)| i);
    let number = rest[..length].trim_end_matches('.');
    let mut value: f64 = number.parse().ok()?;
    let decimals = number.split_once('.').map_or(0, |(_, after)| after.len());
    let mut end = start + number.len();
    let mut marked = false;
    if let Some(after) = text[end..].strip_prefix(['°', 'º']) {
        end = text.len() - after.len();
        marked = decimals >= 2;
        for (part, marks) in [(60.0, &['\'', '′', '’'][..]), (3600.0, &['"', '″', '”'][..])] {
            let rest = text[end..].trim_start_matches(' ');
            let length = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(0);
            let Some(after) = rest[length..].strip_prefix(marks) else { break };
            let more: f64 = rest[..length].parse().ok().filter(|more| *more < 60.0)?;
            value += more / part * if number.starts_with('-') { -1.0 } else { 1.0 };
            end = text.len() - after.len();
            marked = true;
        }
    }
    let rest = text[end..].trim_start_matches(' ');
    if let Some(side) = rest.chars().next().filter(|c| sides.contains(c)) {
        if !rest[1..].starts_with(char::is_alphanumeric) {
            end = text.len() - rest.len() + 1;
            marked |= decimals >= 2;
            if side == sides[1] {
                value = -value;
            }
        }
    }
    Some((Half { value, decimals, marked }, end))
}

// Chinese and Japanese: no spaces, so a place is found from its unit words outwards.

type Chars = [(usize, char)];
const HAN_NUMBERS: &str = "一二三四五六七八九十百〇零";

fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}' | '々' | '〇')
}
fn is_katakana(c: char) -> bool {
    matches!(c, '\u{30a1}'..='\u{30ff}')
}
fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '０'..='９')
}
fn end_of(text: &str, chars: &Chars, at: usize) -> usize {
    chars.get(at).map_or(text.len(), |(byte, _)| *byte)
}
/// The longest of `words` that starts at `at`; its end.
fn word_at(chars: &Chars, at: usize, words: &[&str]) -> Option<usize> {
    let fits = |word: &&&str| word.chars().enumerate().all(|(i, c)| chars.get(at + i).is_some_and(|(_, d)| *d == c));
    words.iter().filter(fits).map(|word| at + word.chars().count()).max()
}
/// The longest of `words` that ends at `end`; its start.
fn word_before(chars: &Chars, end: usize, words: &[&str]) -> Option<usize> {
    let fits = |word: &&&str| end >= word.chars().count() && word_at(chars, end - word.chars().count(), &[**word]).is_some();
    words.iter().filter(fits).map(|word| end - word.chars().count()).min()
}
/// A number in digits or characters from `at`; its end.
fn number(chars: &Chars, at: usize, longest: usize) -> Option<usize> {
    let run = |is: &dyn Fn(char) -> bool| chars[at.min(chars.len())..].iter().take(longest + 1).take_while(|(_, c)| is(*c)).count();
    let length = match run(&is_digit) {
        0 => run(&|c| HAN_NUMBERS.contains(c)),
        digits => digits,
    };
    (1..=longest).contains(&length).then_some(at + length)
}
fn gap(chars: &Chars, at: usize) -> usize {
    at + usize::from(chars.get(at).is_some_and(|(_, c)| *c == ' '))
}

const ROADS: &[&str] = &["路", "街", "大道", "道", "大街", "巷", "胡同", "弄"];
/// No streets, though they end like one.
const NO_ROADS: &[&str] = &[
    "思路", "套路", "电路", "電路", "线路", "線路", "网路", "網路", "铁路", "鐵路", "道路", "出路", "半路", "走路", "问路", "迷路", "高速公路", "知道", "味道", "频道", "頻道", "渠道", "通道", "报道", "報道", "街道", "跑道", "轨道", "管道", "隧道", "地道",
];
/// Nor these by themselves, but "沪青平公路" and "高新南一路" are.
const NO_ROADS_ALONE: &[&str] = &["公路", "马路", "馬路", "一路", "这条街", "那条街", "逛街", "上街"];
const BUILDINGS: &[&str] = &[
    "大厦", "大廈", "大楼", "大樓", "广场", "廣場", "中心", "花园", "花園", "小区", "公寓", "酒店", "宾馆", "科技园", "科學園", "科学园", "工业园", "工業園", "工业区", "产业园",
    "软件园", "创意园", "商城", "购物城", "医院", "醫院", "大学", "大學", "机场", "火车站", "地铁站",
];
/// These say what kind, not which.
const NO_NAMES: &[&str] = &["购物", "城市", "市中", "活动", "商业", "会议", "数据", "服务", "市民", "体育", "文化", "这个", "那个", "一个", "哪个", "我们", "你们", "他们", "公司", "附近", "旁边", "隔壁"];
const REGIONS: &[&str] = &["省", "市", "区", "區", "县", "縣", "镇", "鎮", "乡", "鄉", "村", "街道", "自治区", "自治州", "自治县", "特区"];
const NO_REGIONS: &[&str] = &[
    "小区", "地区", "社区", "园区", "景区", "片区", "专区", "辖区", "校区", "厂区", "城市", "超市", "股市", "门市", "夜市", "上市", "都市", "楼市", "节省", "本市", "本区", "市区", "农村", "全省", "全市",
    "工业区", "工業區", "地區", "社區",
];
/// What stands before an address and is no part of it.
const LEADS: &[&str] = &[
    "在", "到", "去", "住", "是", "来", "來", "往", "从", "從", "寄", "送", "见", "約", "约", "至", "给", "給", "把", "说", "說", "找", "离", "離", "叫", "了", "的", "我", "你", "您", "他", "她", "它",
    "们", "們", "请", "請", "就", "有", "放", "点", "點", "半", "分", "搬", "过", "過", "回", "于", "於", "和", "跟", "及", "或", "也", "还", "還", "这", "這", "那", "址", "位于", "位於", "今天", "明天", "后天", "昨天", "上午", "下午", "中午", "晚上", "早上", "今晚",
    "明晚", "公司", "附近", "家", "取", "拿", "等", "看", "走", "住址", "收货", "先", "再", "都", "会", "會", "要",
    "或者", "以及", "还有", "還有", "然后", "如果", "因为", "所以", "但是", "可以", "直接", "前往", "开车", "打车", "坐车", "停车", "导航", "一下", "出发", "麻烦", "新址", "门口", "上门", "下车", "面试", "集合", "目的地",
];
/// Names that begin with one of those.
const NAMES: &[&str] = &[
    "来宾", "從化", "从化", "从江", "于都", "于洪", "于田", "和平", "和田", "和县", "和顺", "和龙", "分宜", "都匀", "都江堰", "会宁", "会昌", "会展", "会东", "会理", "会同", "会泽", "回民", "回龙", "过境", "到滘", "发展", "先锋", "先烈", "家园", "点军", "还地桥", "成都", "昌都", "於潜",
    "丰都", "江都", "新都", "都昌", "花都", "武都", "于家", "太和", "仁和", "义和", "协和", "平和", "天和", "泰和", "人和", "同和", "三和", "宜都", "望都", "中和", "永和", "雍和", "景和", "祥和", "融和", "谐和", "谢家", "石家庄", "张家", "李家", "王家", "徐家", "陆家", "万家", "国家", "周家", "刘家",
    "陈家", "马家", "杨家", "赵家", "黄家", "吴家", "董家", "郑家", "高家", "皇家", "半山", "分水", "看丹", "走马", "等等",
];
const FLOORS: &[&str] = &[
    "栋", "棟", "幢", "座", "号楼", "號樓", "单元", "單元", "楼", "樓", "层", "層", "室", "房", "户", "期", "梯",
];

/// The start of a name that ends at `end` (its unit word's start): back to a unit word before it or to what doesn't
/// belong to it. None: it can't be told where it begins.
fn name_start(chars: &Chars, end: usize, floor: usize) -> Option<usize> {
    let mut start = end;
    while start > floor && is_han(chars[start - 1].1) && end - start < 9 {
        if start < end && (word_before(chars, start, REGIONS).is_some() || word_before(chars, start, BUILDINGS).is_some()) {
            break;
        }
        start -= 1;
    }
    let whole = start;
    let mut at = start;
    // Past the last lead word.
    while at < end {
        let named = (at.saturating_sub(2)..=at).filter_map(|from| word_at(chars, from, NAMES)).max().filter(|to| *to > at);
        if let Some(to) = named {
            at = to;
        } else if let Some(to) = word_at(chars, at, LEADS) {
            start = to;
            at = to;
        } else {
            at += 1;
        }
    }
    (start <= end && (start > whole || end - whole < 9)).then_some(start)
}

/// Back over the regions before `start` ("广东省深圳市南山区"): where they begin, and whether there are any.
fn regions(chars: &Chars, start: usize) -> (usize, bool) {
    let (mut start, mut any) = (start, false);
    // More than six there never are; a hostile text could go on.
    for _ in 0..6 {
        let end = if start > 0 && chars[start - 1].1 == ' ' { start - 1 } else { start };
        let Some(unit) = word_before(chars, end, REGIONS).filter(|_| word_before(chars, end, NO_REGIONS).is_none()) else {
            return (start, any);
        };
        let Some(name) = name_start(chars, unit, 0).filter(|name| unit - name >= 1) else { return (start, any) };
        (start, any) = (name, true);
    }
    (start, any)
}

/// Buildings, floors and rooms from `at` on; their end.
fn inside(chars: &Chars, mut at: usize) -> usize {
    loop {
        let from = gap(chars, at);
        let letter = from + usize::from(chars.get(from).is_some_and(|(_, c)| c.is_ascii_uppercase()));
        let count = number(chars, letter, 5).unwrap_or(letter);
        if count > from {
            if let Some(end) = word_at(chars, count, FLOORS) {
                at = end;
                // "3单元502", "A座1203"
                if let Some(room) = number(chars, at, 4).filter(|room| room - at >= 3 && is_digit(chars[at].1)) {
                    let next = chars.get(room).map(|(_, c)| *c);
                    if next.is_none_or(|c| !c.is_alphanumeric()) {
                        at = room;
                    }
                }
                continue;
            }
        }
        if let Some(end) = word_at(chars, from, BUILDINGS) {
            at = end;
            continue;
        }
        // A building's name, unless the sentence goes on.
        let name = (from + 2..chars.len().min(from + 11)).find(|at| word_at(chars, *at, BUILDINGS).is_some());
        if let Some(unit) = name.filter(|unit| chars[from..*unit].iter().all(|(_, c)| is_han(*c) || c.is_ascii_alphanumeric())) {
            if name_start(chars, unit, from) == Some(from) {
                at = word_at(chars, unit, BUILDINGS).unwrap_or(unit);
                continue;
            }
        }
        return at;
    }
}

fn chinese(text: &str, chars: &Chars, found: &mut Vec<Place>) {
    let mut done = 0;
    for at in 0..chars.len() {
        if at < done || !is_han(chars[at].1) {
            continue;
        }
        if let Some((start, end)) = road(chars, at).or_else(|| building(chars, at)).filter(|(start, _)| *start >= done) {
            found.push(Place { start: chars[start].0, end: end_of(text, chars, end), at: None });
            done = end;
        }
    }
}

/// A road whose unit word starts at `at`, with a number, or crossing another one.
fn road(chars: &Chars, at: usize) -> Option<(usize, usize)> {
    let after = word_at(chars, at, ROADS)?;
    let crossing = word_at(chars, after, &["与", "與", "和", "/", "、"]);
    let next = gap(chars, after);
    if crossing.is_none() && number(chars, next, 5).is_none() {
        return None;
    }
    let start = name_start(chars, at, 0)?;
    let (from, placed) = regions(chars, start);
    if word_before(chars, after, NO_ROADS).is_some() || word_before(chars, after, NO_ROADS_ALONE).is_some_and(|word| word <= start) || at == start {
        return None;
    }
    // "道" alone ends too many words.
    let wide = after - at > 1 || chars[at].1 != '道';
    if !placed && (at - start < 2 || !wide) {
        return None;
    }
    let mut next = next;
    // "信義路五段7號", "100巷5弄3號"
    let mut end = None;
    loop {
        let Some(count) = number(chars, next, 5) else { break };
        let count = match chars.get(count) {
            Some((_, '-' | '之' | '－')) => number(chars, count + 1, 4).unwrap_or(count),
            _ => count,
        };
        if let Some(to) = word_at(chars, count, &["段", "巷", "弄"]) {
            end = (chars[to - 1].1 != '段').then_some(to);
            next = to;
            continue;
        }
        if let Some(to) = word_at(chars, count, &["号", "號"]) {
            let other = ["线", "線", "码", "碼", "机", "店", "公路", "文件", "选手", "桌", "球", "员", "開", "开业", "开张", "发货", "放假", "上午", "下午", "晚上", "中午", "早上", "之前", "以前", "开始", "左右", "出发", "样", "出口", "入口", "服务区", "型", "台"];
            if word_at(chars, to, &other).is_some() {
                return None;
            }
            let house = word_at(chars, to, &["楼", "樓", "院", "门", "門"]).unwrap_or(to);
            return Some((from, inside(chars, house)));
        }
        break;
    }
    if let Some(end) = end {
        return Some((from, inside(chars, end)));
    }
    let other = crossing?;
    let unit = (other + 1..chars.len().min(other + 8)).find(|at| word_at(chars, *at, ROADS).is_some())?;
    let to = word_at(chars, unit, ROADS)?;
    let end = word_at(chars, to, &["交叉口", "交叉路口", "交汇处", "交界处", "路口", "口", "交界"])?;
    chars[other..unit].iter().all(|(_, c)| is_han(*c)).then_some((from, end))
}

/// A building whose unit word starts at `at`, with a floor or a region.
fn building(chars: &Chars, at: usize) -> Option<(usize, usize)> {
    let after = word_at(chars, at, BUILDINGS)?;
    let start = name_start(chars, at, 0)?;
    let least = if word_at(chars, at, &["中心"]).is_some() { 3 } else { 2 };
    let which = at - start >= least && !NO_NAMES.iter().any(|name| word_at(chars, start, &[name]) == Some(at));
    if !which {
        return None;
    }
    let (from, placed) = regions(chars, start);
    let end = inside(chars, after);
    (placed || end > after).then_some((from, end))
}

const PREFECTURES: &[&str] = &[
    "北海道", "青森県", "岩手県", "宮城県", "秋田県", "山形県", "福島県", "茨城県", "栃木県", "群馬県", "埼玉県", "千葉県", "東京都", "神奈川県", "新潟県", "富山県", "石川県", "福井県", "山梨県", "長野県", "岐阜県", "静岡県", "愛知県", "三重県",
    "滋賀県", "京都府", "大阪府", "兵庫県", "奈良県", "和歌山県", "鳥取県", "島根県", "岡山県", "広島県", "山口県", "徳島県", "香川県", "愛媛県", "高知県", "福岡県", "佐賀県", "長崎県", "熊本県", "大分県", "宮崎県", "鹿児島県", "沖縄県",
];

/// "〒150-0041 東京都渋谷区神南1-19-11 パークウェースクエア2階"
fn japanese(text: &str, chars: &Chars, found: &mut Vec<Place>) {
    let dash = |c: char| matches!(c, '-' | '−' | '－' | 'ー' | '‐' | '–');
    let kana = chars.iter().any(|(_, c)| is_katakana(*c) && *c != 'ー' || matches!(c, '\u{3041}'..='\u{309f}'));
    let mut at = 0;
    while at < chars.len() {
        if !is_digit(chars[at].1) && !HAN_NUMBERS.contains(chars[at].1) || at == 0 {
            at += 1;
            continue;
        }
        // The number: "1-19-11", "1丁目19番11号", "2丁目"
        let (mut end, mut parts, mut named) = (at, 0, false);
        while let Some(next) = number(chars, end, 4) {
            parts += 1;
            end = next;
            if let Some(to) = word_at(chars, end, &["丁目", "番地", "番", "号", "號"]) {
                named |= to - end == 2;
                end = to;
                end += usize::from(chars.get(end).is_some_and(|(_, c)| dash(*c) || *c == 'の') && number(chars, end + 1, 4).is_some());
            } else if chars.get(end).is_some_and(|(_, c)| dash(*c) || *c == 'の') && number(chars, end + 1, 4).is_some() {
                end += 1;
            } else {
                break;
            }
        }
        let first = at;
        at = end.max(at + 1);
        if parts < 2 && !named || chars.get(end).is_some_and(|(_, c)| matches!(c, '年' | '月' | '日' | '時' | '円' | '%' | '人' | '回' | ':' | '元')) {
            continue;
        }
        // Back over the names before it, to the region or to where the sentence was.
        let mut start = first;
        while start > 0 && first - start < 30 {
            let c = chars[start - 1].1;
            let joins = matches!(c, 'が' | 'の' | 'つ') && start > 1 && is_han(chars[start - 2].1) && is_han(chars[start].1);
            let space = c == ' ' && start > 1 && (is_han(chars[start - 2].1) || is_katakana(chars[start - 2].1));
            if !(is_han(c) || is_katakana(c) || joins || space) {
                break;
            }
            start -= 1;
        }
        let region = (start..first).find(|at| word_at(chars, *at, PREFECTURES).is_some());
        start = region.unwrap_or(start);
        let other = ["市场", "市場", "市价", "市面", "市值", "市民", "市内", "市长", "市長", "区域", "區域", "区块", "区别", "区間", "区间", "区分", "村民", "村里", "町内"];
        let ward = (start + 1..first)
            .filter(|at| matches!(chars[*at].1, '区' | '市' | '町' | '村' | '郡') && word_at(chars, *at, &other).is_none() && word_before(chars, *at + 1, NO_REGIONS).is_none())
            .last();
        // Between the ward and the number stands the quarter's name.
        if ward.is_none_or(|ward| first - ward < 2) || word_before(chars, first, &["路", "街", "号", "园", "厦"]).is_some() {
            continue;
        }
        // Chinese writes "10-20" of anything, so it has to look Japanese, or like nothing else.
        if !(kana || named || region.is_some() || chars[..start].iter().any(|(_, c)| *c == '〒')) {
            continue;
        }
        let code: Vec<char> = chars[..start].iter().rev().map(|(_, c)| *c).skip_while(|c| *c == ' ').take(9).collect();
        if code.last() == Some(&'〒') && code.len() == 9 {
            start = (0..start).rev().find(|at| chars[*at].1 == '〒').unwrap_or(start);
        }
        // The building.
        let from = gap(chars, end);
        let name = chars[from.min(chars.len())..].iter().take_while(|(_, c)| is_han(*c) || is_katakana(*c) || c.is_ascii_alphanumeric()).count().min(20);
        let units = ["ビル", "タワー", "マンション", "ハイツ", "荘", "館", "スクエア", "プラザ", "センター"];
        if let Some(to) = (from + 1..from + name).filter_map(|at| word_at(chars, at, &units)).max() {
            end = to;
        }
        let floor = gap(chars, end);
        if let Some(to) = number(chars, floor, 4).and_then(|to| word_at(chars, to, &["階", "F", "号室"])) {
            end = to;
        }
        found.push(Place { start: chars[start].0, end: end_of(text, chars, end), at: None });
        at = end.max(at);
    }
}

// Everything written with spaces.

struct Word<'a> {
    start: usize,
    end: usize,
    is: &'a str,
    low: String,
}

fn is_hangul(c: char) -> bool {
    matches!(c, '\u{ac00}'..='\u{d7a3}')
}

/// Words, numbers and signs; a line's end is one too. "3.14", "10:30" and "1,500" stay whole, so none is a house number.
fn words(text: &str) -> Vec<Word<'_>> {
    let mut words: Vec<Word> = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        if c.is_whitespace() && c != '\n' {
            continue;
        }
        let mut end = start + c.len_utf8();
        // "3층에서"
        let floor = matches!(c, '층' | '호') && words.last().is_some_and(|w| w.end == start && w.is.ends_with(|c: char| c.is_ascii_digit()));
        if c.is_alphanumeric() && !floor {
            let mut last = c;
            while let Some(&(at, next)) = chars.peek() {
                let then = text[at + next.len_utf8()..].chars().next();
                let digits = last.is_ascii_digit() && then.is_some_and(|c| c.is_ascii_digit());
                let inner = match next {
                    '\'' | '’' | '-' => then.is_some_and(char::is_alphanumeric),
                    '.' | ':' | ',' | '/' => digits,
                    _ => next.is_alphanumeric() && is_hangul(last) == is_hangul(next) && is_han(last) == is_han(next),
                };
                if !inner {
                    break;
                }
                (last, end) = (next, at + next.len_utf8());
                chars.next();
            }
        }
        words.push(Word { start, end, is: &text[start..end], low: text[start..end].to_lowercase() });
    }
    words
}

/// "15", "221b", "12-14", "7/3"; of at most `most` digits.
fn house(word: &Word, most: usize) -> bool {
    word.is.starts_with(|c: char| c.is_ascii_digit() && c != '0')
        && word.is.split(['-', '/']).count() <= 2
        && word.is.split(['-', '/']).all(|part| {
            let digits = part.bytes().take_while(u8::is_ascii_digit).count();
            let rest = &part[digits..];
            (1..=most).contains(&digits) && rest.chars().count() <= 1 && rest.chars().all(|c| c.is_alphabetic() && c < '\u{530}')
        })
}
fn big(word: &Word) -> bool {
    word.is.starts_with(char::is_uppercase) && word.is.chars().count() > 1
}
fn is(words: &[Word], at: usize, one_of: &[&str]) -> bool {
    words.get(at).is_some_and(|word| one_of.contains(&word.low.as_str()))
}

/// What follows a number that is no house's.
const MONTHS: &[&str] = &["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december", "jan", "feb", "mar", "apr", "jun", "jul", "aug", "sep", "sept", "oct", "nov", "dec"];
const COUNTED: &[&str] = &[
    "%", "€", "$", "£", "°", "₽", "₩", "¥", ":", "minutes", "minute", "min", "mins", "minuten", "uhr", "h", "hours", "hour", "hrs", "heures", "heure", "euros", "euro", "eur", "usd", "km", "m", "cm", "mm", "kg", "g", "am", "pm", "a.m", "p.m", "people", "persons", "personen", "personnes",
    "personas", "years", "year", "jahre", "jahren", "ans", "años", "días", "dias", "horas", "hora", "ore", "giorni", "anni", "tage", "tagen", "stunden", "wochen", "days", "weeks", "months", "times", "fois", "mal", "veces", "january", "february", "march", "april", "may", "june", "july",
    "august", "september", "october", "november", "december", "januar", "februar", "märz", "mai", "juni", "juli", "oktober", "dezember", "janvier", "février", "mars", "avril", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre", "enero", "febrero", "marzo", "abril",
    "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre", "gennaio", "febbraio", "aprile", "maggio", "giugno", "luglio", "settembre", "ottobre", "dicembre", "минут", "минуты", "минута", "мин", "час", "часа", "часов", "руб", "рублей", "км", "м", "раз", "раза", "лет",
    "человек", "дней", "дня", "квартир", "квартиры", "этажей", "января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря", "분", "시", "시간", "원", "명", "개", "번", "일", "월", "년", "km로", "퍼센트", "살", "배", "점", "위", "층",
];

fn street(text: &str, words: &[Word], at: usize) -> Option<(usize, usize)> {
    let first = words[at].is.chars().next()?;
    if is_hangul(first) {
        return korean(words, at);
    }
    if matches!(first, '\u{400}'..='\u{4ff}') {
        return russian(words, at);
    }
    let priced = at > 0 && ["$", "€", "£", "#", "№", "+", "¥", "/", "-"].contains(&words[at - 1].is);
    if first.is_ascii_digit() {
        return (!priced && house(&words[at], 5)).then(|| number_first(text, words, at)).flatten();
    }
    name_first(text, words, at)
}

const SMALL: &[&str] = &["de", "du", "des", "la", "le", "les", "del", "della", "delle", "dei", "degli", "di", "da", "do", "dos", "das", "el", "los", "las", "y", "e", "et", "en", "lo", "van", "der", "den", "het", "am", "im", "an", "zum", "zur", "of", "the", "san", "santa"];
const NUMBER_FIRST: &[&str] = &["rue", "avenue", "av", "ave", "boulevard", "bd", "blvd", "place", "quai", "impasse", "allée", "allee", "chemin", "route", "cours", "square", "passage", "ruelle", "faubourg"];
const STREETS: &[&str] = &["street", "st", "avenue", "ave", "road", "rd", "boulevard", "blvd", "lane", "ln", "drive", "dr", "way", "court", "ct", "place", "pl", "square", "sq", "terrace", "parkway", "pkwy", "highway", "hwy", "crescent", "close", "quay", "row", "alley", "gardens", "grove", "hill"];
/// What may stand after an address in a sentence, in small letters.
const GOES_ON: &[&str] = &["in", "at", "near", "and", "then", "on", "by", "tomorrow", "tonight", "today", "is", "for", "from", "to", "or", "if", "next", "opposite", "behind", "this", "with", "before", "after", "around", "please", "where", "which", "when", "not", "but", "as", "until"];
const CITIES: &[&str] = &[
    "paris", "london", "berlin", "madrid", "barcelona", "rome", "roma", "milan", "milano", "lisbon", "lisboa", "amsterdam", "brussels", "bruxelles", "brussel", "vienna", "wien", "munich", "münchen", "hamburg", "köln", "cologne", "frankfurt", "zürich", "zurich", "geneva", "genève", "lyon", "marseille",
    "toulouse", "bordeaux", "lille", "nice", "nantes", "strasbourg", "dublin", "edinburgh", "manchester", "boston", "chicago", "seattle", "houston", "dallas", "austin", "miami", "philadelphia", "toronto", "montréal", "montreal", "vancouver", "sydney", "melbourne", "singapore", "shenzhen", "shanghai", "beijing",
    "guangzhou", "tokyo", "osaka", "seoul", "warszawa", "warsaw", "kraków", "praha", "prague", "budapest", "stockholm", "oslo", "copenhagen", "københavn", "helsinki", "istanbul", "ankara", "athens", "valencia", "sevilla", "porto", "torino", "napoli", "firenze", "venezia", "bologna", "rotterdam", "utrecht",
];

/// "12 rue de Rivoli, 75001 Paris", "221b Baker Street", "1600 Pennsylvania Avenue NW, Washington, DC 20500"
fn number_first(text: &str, words: &[Word], at: usize) -> Option<(usize, usize)> {
    let year = words[at].is.len() == 4 && ["19", "20"].iter().any(|century| words[at].is.starts_with(century));
    if at > 0 && (is(words, at - 1, &["top", "chapter", "version", "page", "no", "order", "room", "over", "about"]) || year && is(words, at - 1, &["in", "since", "by", "of", "during", "en", "from", "until"])) {
        return None;
    }
    if at > 0 && is(words, at - 1, MONTHS) {
        return None;
    }
    let mut next = at + 1;
    next += usize::from(is(words, next, &["bis", "ter", "quater"]));
    next += usize::from(is(words, next, &[","]));
    if is(words, next, NUMBER_FIRST) {
        let kind = next;
        next += 1;
        next += usize::from(is(words, next, &["."]));
        let from = next;
        let mut last = None;
        while next < words.len() && next < from + 7 {
            let small = is(words, next, SMALL);
            let elided = words[next].low.starts_with(['l', 'd']) && words[next].is[1..].starts_with(['\'', '’']);
            if big(&words[next]) || elided && words[next].is.len() > 3 {
                last = Some(next + 1);
            } else if !small {
                break;
            }
            next += 1;
        }
        // In small letters only after "de", where a street's name can't be missed: one word.
        let small = from..next;
        if last.is_none() && is(words, small.start, &["de", "du", "des", "la", "le", "les"]) && small.end > small.start && !is(words, kind, &["place", "route", "cours", "square", "passage"]) {
            let named = words.get(next).is_some_and(|w| w.low.chars().count() >= 4 && w.is.chars().all(|c| c.is_alphabetic() || matches!(c, '-' | '’' | '\'')));
            last = (named && !is(words, next, &["distance", "suite", "large", "plus", "monde", "marche", "chez", "cette", "notre", "votre", "retard"])).then_some(next + 1);
        }
        // "120 Square Meters", "3 Place Settings": with a capital they need more.
        let end = town(text, words, last?);
        let english = is(words, kind, &["place", "square", "route", "passage", "cours"]) && (big(&words[kind]) && !is(words, from, SMALL) && end == last? || is(words, from, &["meters", "metres", "meter", "feet", "foot", "miles", "kilometers", "inches", "root"]));
        return (!english).then_some((at, end));
    }
    if is(words, next - 1, &[","]) {
        return None; // "March 5, Wall Street": only French writes one there
    }
    let from = next;
    next += usize::from(is(words, next, &["n", "s", "e", "w", "north", "south", "east", "west"]) && words[next].is.starts_with(char::is_uppercase));
    let named = next;
    while next < words.len() && next < named + 4 {
        let ordinal = words[next].is.starts_with(|c: char| c.is_ascii_digit()) && ["st", "nd", "rd", "th"].iter().any(|end| words[next].low.ends_with(end));
        if next > named && is(words, next, STREETS) && (big(&words[next]) || !big(&words[named])) {
            break;
        }
        if !(big(&words[next]) || ordinal || next == named && words[next].is.chars().all(char::is_alphabetic) && words[next].is.len() >= 4) {
            return None;
        }
        next += 1;
    }
    // "10 downing street" too; more than one never stands before "street" in the singular, but "3 broken street lamps".
    if next == named || !is(words, next, STREETS) || from == words.len() || words[at].is == "1" && !big(&words[named]) {
        return None;
    }
    let small = !big(&words[named]) && !words[named].is.starts_with(|c: char| c.is_ascii_digit());
    let compound = at > 0 && is(words, at - 1, &["a", "an", "the", "this", "that", "one", "my", "our", "your", "each", "every"]) || is(words, named, STREETS) || is(words, named, &["side", "high", "track", "line", "mile", "hour", "minute", "star", "wheel", "more", "other", "same", "whole"]);
    if small && (compound || !is(words, next, &["street", "road", "avenue", "lane", "boulevard"]) || next > named + 1) {
        return None;
    }
    next += 1;
    let after = words.get(next);
    let goes = after.is_none_or(|word| !word.is.starts_with(char::is_alphabetic) || word.is.starts_with(char::is_uppercase) || GOES_ON.contains(&word.low.as_str()));
    if !goes {
        return None;
    }
    if is(words, next, &["."]) && words.get(next + 1).is_some_and(|word| big(word) || word.is == ",") && words[next - 1].is.len() <= 4 && town(text, words, next + 1) > next + 1 {
        next += 1;
    }
    next += usize::from(is(words, next, &["nw", "ne", "sw", "se", "n", "s", "e", "w"]) && words[next].is.starts_with(char::is_uppercase));
    let unit = next + usize::from(is(words, next, &[","]));
    if is(words, unit, &["apt", "suite", "unit", "floor", "flat", "ste", "room", "#"]) {
        let number = unit + 1 + usize::from(is(words, unit + 1, &["."]));
        if words.get(number).is_some_and(|word| word.is.starts_with(|c: char| c.is_ascii_digit()) || word.is.len() == 1) {
            next = number + 1;
        }
    }
    // "No. 15 Keyuan Road, Nanshan District, Shenzhen", as Chinese ones are translated.
    while is(words, next, &[","]) {
        let unit = (next + 2..next + 5).find(|at| is(words, *at, &["district", "subdistrict", "city", "province", "county", "town"]) && big(&words[*at]));
        let Some(unit) = unit.filter(|unit| words[next + 1..*unit].iter().all(big)) else { break };
        next = unit + 1;
    }
    let numbered = at >= 2 && is(words, at - 1, &["."]) && is(words, at - 2, &["no"]);
    Some((if numbered { at - 2 } else { at }, town(text, words, next)))
}

const TYPE_FIRST: &[&str] = &[
    "calle", "c", "avenida", "avda", "av", "plaza", "plaça", "paseo", "passeig", "carrer", "ronda", "camino", "carretera", "via", "viale", "piazza", "piazzale", "corso", "largo", "vicolo", "rua", "praça", "travessa", "estrada", "alameda", "ul", "ulica", "al", "aleja", "aleje", "pl", "plac", "os", "jl", "jalan", "rruga", "strada", "bulevardul",
];
const ONE_WORD: &[&str] = &["straße", "strasse", "gasse", "allee", "damm", "weg", "platz", "straat", "laan", "plein", "gracht", "kade", "singel", "gatan", "vägen", "gata", "gate", "veien", "vej", "vejen", "gade", "katu", "utca", "str"];
const NO_STREET: &[&str] = &["kakugata", 
    "umweg", "heimweg", "hinweg", "rückweg", "ausweg", "schulweg", "arbeitsweg", "parkplatz", "sitzplatz", "stellplatz", "arbeitsplatz", "spielplatz", "zeltplatz", "campingplatz", "studienplatz", "listenplatz", "tabellenplatz", "startplatz", "flugplatz", "sportplatz", "fensterplatz", "stehplatz", "liegeplatz", "fußballplatz",
    "colgate", "tailgate", "investigate", "navigate", "delegate", "aggregate", "propagate", "watergate", "norwegian",
];

/// "Hauptstraße 5, 10115 Berlin", "Calle Mayor, 12", "Via Roma 10", "ul. Długa 7", "Atatürk Caddesi No: 5"
fn name_first(text: &str, words: &[Word], at: usize) -> Option<(usize, usize)> {
    let numbered = |mut next: usize| {
        next += usize::from(is(words, next, &[","]));
        if is(words, next, &["no", "nº", "n°", "n", "núm", "num", "nr"]) {
            next += 1;
            next += usize::from(is(words, next, &[".", ":", "º", "°"]));
        }
        let year = |word: &Word| word.is.len() == 4 && ["19", "20"].iter().any(|century| word.is.starts_with(century));
        let fits = words.get(next).is_some_and(|word| house(word, 4) && !year(word)) && !is(words, next + 1, COUNTED);
        fits.then_some(next + 1)
    };
    // One word, or the kind after its name: "Berliner Straße 12".
    let word = &words[at];
    let dot = |at: usize| at + 1 + usize::from(is(words, at + 1, &["."]));
    if big(word) && !NO_STREET.contains(&word.low.as_str()) {
        let own = |end: &&str| word.low.strip_suffix(*end).is_some_and(|name| name.chars().count() >= 3 && !name.ends_with(char::is_whitespace));
        let abbreviated = word.low.ends_with("str") && is(words, at + 1, &["."]);
        if ONE_WORD.iter().filter(|end| **end != "str").any(|end| own(&end)) || abbreviated && word.low.chars().count() >= 6 {
            if let Some(end) = numbered(dot(at)) {
                return Some((at, town(text, words, end)));
            }
        }
        let kind = at + 1;
        let adjective = ["er", "en", "s", "sche", "a"].iter().any(|end| word.low.ends_with(end)) && word.low.chars().count() >= 5 || word.is.contains('-');
        let turkish = is(words, kind, &["caddesi", "sokak", "sokağı", "bulvarı"]) || is(words, kind, &["cad", "sok"]) && is(words, kind + 1, &["."]);
        let placed = is(words, kind, &["straße", "strasse", "str", "platz", "allee", "weg", "ring", "damm", "ufer", "chaussee"]) && adjective && big(&words[kind]);
        if turkish || placed && !is(words, at, &["unser", "unseren", "meinen", "seinen", "deinen", "ihren", "dieser", "diesen", "einen", "unter", "hinter", "unserer", "dritter", "zweiter", "erster", "ersten", "zweiten", "dritten", "letzten", "nächsten", "guten", "besten"]) {
            if let Some(end) = numbered(dot(kind)) {
                return Some((at, town(text, words, end)));
            }
        }
    }
    if !is(words, at, TYPE_FIRST) {
        return None;
    }
    let short = word.is.len() <= 2;
    let mut next = at + 1;
    let slash = is(words, at, &["c"]);
    if slash && !is(words, next, &["/"]) || is(words, at, &["al"]) && at > 0 && is(words, at - 1, &["et"]) {
        return None; // "Vitamin C. Take 2"
    }
    if is(words, next, &[".", "/"]) {
        next += 1;
    } else if short || word.is.starts_with(char::is_lowercase) && is(words, at, &["via", "largo", "corso", "strada", "os"]) {
        return None;
    }
    let from = next;
    let mut last = None;
    while next < words.len() && next < from + 6 {
        if big(&words[next]) {
            last = Some(next + 1);
        } else if !is(words, next, SMALL) && !(is(words, next, &["."]) && next > from) {
            break;
        }
        next += 1;
    }
    // "Via USB 3"
    if !words[from..last?].iter().any(|word| big(word) && word.is.chars().any(char::is_lowercase)) {
        return None;
    }
    numbered(last?).map(|end| (at, town(text, words, end)))
}

/// Past "75001 Paris", "London SW1A 2AA" or "Washington, DC 20500" from `at` on; `at` where there is none. A town without
/// a code counts only if it is one of the well-known, since any word may follow.
fn town(text: &str, words: &[Word], at: usize) -> usize {
    let next = at + usize::from(is(words, at, &[",", "\n", "-", "–"]));
    let next = next + usize::from(next > at && is(words, next, &["\n"]));
    let name = |from: usize| {
        let mut end = from;
        while end < words.len() && end < from + 4 {
            let goes = end == from || is(words, end - 1, &["le", "la", "les", "los", "las", "san", "santa", "saint", "st", "new", "den", "bad", "port", "el", "são", "rio", "de", "am", "an", "der", "sur", "of", "hong", "buenos", "tel"]);
            let small = end > from && is(words, end, &["de", "am", "an", "der", "sur", "of", "la"]) && words.get(end + 1).is_some_and(big);
            if !(goes && big(&words[end]) || small) {
                break;
            }
            end += 1;
        }
        end
    };
    let code = |at: usize, sizes: &[usize]| words.get(at).is_some_and(|word| sizes.contains(&word.is.len()) && word.is.bytes().all(|b| b.is_ascii_digit()));
    let country = |end: usize| {
        let to = end + usize::from(is(words, end, &[","]));
        if is(words, to, &["france", "germany", "deutschland", "spain", "españa", "italy", "italia", "uk", "usa", "portugal", "belgium", "belgique", "netherlands", "nederland", "switzerland", "suisse", "schweiz", "austria", "österreich", "poland", "polska", "canada", "australia", "china", "singapore"]) && words[to].is.starts_with(char::is_uppercase) {
            to + 1
        } else {
            end
        }
    };
    let lettered = words.get(next + 1).is_some_and(|w| w.is.len() == 2 && w.is.bytes().all(|b| b.is_ascii_uppercase()));
    if code(next, &[4, 5]) && !lettered && words.get(next + 1).is_some_and(big) {
        return country(name(next + 1));
    }
    // "1012 AB Amsterdam", "00-950 Warszawa"
    if code(next, &[4]) && lettered || words.get(next).is_some_and(|w| w.is.len() == 6 && w.is.as_bytes().get(2) == Some(&b'-') && w.is.bytes().filter(u8::is_ascii_digit).count() == 5) {
        let from = next + if words[next].is.len() == 4 { 2 } else { 1 };
        return if words.get(from).is_some_and(big) { country(name(from)) } else { from };
    }
    // Capitals before the code or the state: up to three.
    for length in 1..=3 {
        let end = next + length;
        if end > words.len() || !words[next..end].iter().all(big) {
            break;
        }
        let mut to = end + usize::from(is(words, end, &[","]));
        let state = words.get(to).is_some_and(|w| w.is.len() == 2 && w.is.bytes().all(|b| b.is_ascii_uppercase()));
        to += usize::from(state);
        if state && code(to, &[5]) {
            return country(to + 1);
        }
        // Great Britain's: "SW1A 2AA"
        let outer = words.get(to).is_some_and(|w| (2..=4).contains(&w.is.len()) && w.is.starts_with(|c: char| c.is_ascii_uppercase()) && w.is.bytes().any(|b| b.is_ascii_digit()));
        let inner = words.get(to + 1).is_some_and(|w| w.is.len() == 3 && w.is.as_bytes()[0].is_ascii_digit() && w.is[1..].bytes().all(|b| b.is_ascii_uppercase()));
        if outer && inner {
            return country(to + 2);
        }
    }
    let known = |length: usize| words.get(next + length - 1).map(|last| text[words[next].start..last.end].to_lowercase());
    if known(1).is_some_and(|name| CITIES.contains(&name.as_str())) && big(&words[next]) {
        return country(next + 1);
    }
    if known(2).is_some_and(|name| ["new york", "los angeles", "san francisco", "hong kong", "den haag", "são paulo", "buenos aires", "rio de janeiro", "mexico city", "tel aviv"].contains(&name.as_str())) {
        return country(next + 2);
    }
    at
}

const RUSSIAN: &[&str] = &[
    "ул", "улица", "улице", "улицу", "улицы", "пр-т", "пр-кт", "просп", "проспект", "проспекте", "проспекту", "проспекта", "пер", "переулок", "переулке", "пл", "площадь", "площади", "ш", "шоссе", "бул", "б-р", "бульвар", "бульваре", "наб", "набережная", "набережной", "проезд", "проезде", "тупик", "аллея",
];
const RUSSIAN_CITIES: &[&str] = &["москва", "санкт-петербург", "спб", "петербург", "новосибирск", "екатеринбург", "казань", "нижний", "челябинск", "самара", "омск", "ростов-на-дону", "уфа", "красноярск", "воронеж", "пермь", "волгоград", "краснодар", "сочи", "владивосток", "хабаровск", "минск", "киев", "алматы", "тюмень", "иркутск"];

/// "г. Москва, ул. Ленина, д. 5, кв. 12", "Невский проспект, 28"
fn russian(words: &[Word], at: usize) -> Option<(usize, usize)> {
    if !is(words, at, RUSSIAN) {
        return None;
    }
    let after = at + 1 + usize::from(is(words, at + 1, &["."]));
    let mut next = after;
    // "8 Марта", "50 лет Октября"
    let ordinal = words.get(next).is_some_and(|word| house(word, 2) || word.is.contains('-')) && words.get(next + 1).is_some_and(big);
    next += usize::from(ordinal);
    while next < words.len() && next < after + 4 && (big(&words[next]) || is(words, next, &["."]) && words[next - 1].is.chars().count() == 1 || words[next].is.chars().count() == 1 && words[next].is.starts_with(char::is_uppercase)) {
        next += 1;
    }
    let mut start = at;
    if next == after {
        // The name stands before: "Невский проспект"
        let name = at.checked_sub(1).filter(|name| big(&words[*name]) && ["ий", "ый", "ой", "ая", "ое", "ом", "ого", "ую", "ем"].iter().any(|end| words[*name].low.ends_with(end)))?;
        start = name;
    }
    let house_at = |mut next: usize| {
        next += usize::from(is(words, next, &[","]));
        if is(words, next, &["д", "дом", "доме", "дома"]) {
            next += 1;
            next += usize::from(is(words, next, &["."]));
        }
        (words.get(next).is_some_and(|word| house(word, 4)) && !is(words, next + 1, COUNTED)).then_some(next + 1)
    };
    let mut end = house_at(next)?;
    loop {
        let unit = end + usize::from(is(words, end, &[","]));
        let number = unit + 1 + usize::from(is(words, unit + 1, &["."]));
        if is(words, unit, &["к", "корп", "корпус", "стр", "строение", "кв", "квартира", "оф", "офис", "подъезд", "под", "эт", "этаж"]) && words.get(number).is_some_and(|word| house(word, 4)) {
            end = number + 1;
        } else {
            break;
        }
    }
    // The town before it.
    let comma = start.checked_sub(1).filter(|at| is(words, *at, &[","])).unwrap_or(start);
    if let Some(city) = comma.checked_sub(1).filter(|city| big(&words[*city])) {
        let dot = city.checked_sub(1).filter(|at| is(words, *at, &["."])).unwrap_or(city);
        let marked = dot.checked_sub(1).filter(|at| is(words, *at, &["г", "город", "городе", "гор"]));
        if let Some(from) = marked.or(is(words, city, RUSSIAN_CITIES).then_some(city)) {
            start = from;
            let code = from.checked_sub(1).filter(|at| is(words, *at, &[","])).unwrap_or(from);
            if let Some(code) = code.checked_sub(1).filter(|at| words[*at].is.len() == 6 && words[*at].is.bytes().all(|b| b.is_ascii_digit())) {
                start = code;
            }
        }
    }
    Some((start, end))
}

const KOREAN: &[&str] = &["서울", "서울시", "부산", "대구", "인천", "광주", "대전", "울산", "세종", "경기", "강원", "충북", "충남", "전북", "전남", "경북", "경남", "제주"];
const NO_KOREAN: &[&str] = &[
    "친구", "입구", "출구", "야구", "축구", "농구", "누구", "도구", "가구", "연구", "지구", "요구", "다시", "역시", "잠시", "혹시", "택시", "표시", "즉시", "몇시", "운동", "행동", "활동", "자동", "이동", "감동", "정도", "지도", "태도", "속도", "온도", "하면", "그러면", "아니면", "가면", "오면", "보면", "라면", "화면", "장면", "반면",
    "만약", "공동", "노동", "변동", "작동", "수동", "진동", "충동", "당시", "일시", "동시", "접시", "가시", "제시",
];
const NO_KOREAN_ROADS: &[&str] = &["그대로", "제대로", "이대로", "마음대로", "맘대로", "멋대로", "뜻대로", "반대로", "차례로", "별도로", "실제로", "최대로", "정말로", "진짜로", "앞으로", "뒤로", "아래로", "위로", "지하철로", "택시로", "버스로", "카드로", "평균으로", "골목길", "지름길", "오솔길", "하는길", "가는길", "오는길", "출근길", "퇴근길"];

/// "서울특별시 강남구 테헤란로 152, 3층", "강남대로 396에서"
fn korean(words: &[Word], at: usize) -> Option<(usize, usize)> {
    let road = &words[at];
    let length = road.is.chars().count();
    let lot = ["동", "리", "가"].iter().any(|end| road.is.ends_with(end)) && length >= 2 && !NO_KOREAN.contains(&road.is);
    let named = (road.is.ends_with('로') || road.is.ends_with('길')) && length >= 3 && !road.is.ends_with("으로") && !NO_KOREAN_ROADS.contains(&road.is);
    if !lot && !named {
        return None;
    }
    let region = |word: &Word| {
        let count = word.is.chars().count();
        KOREAN.contains(&word.is) || (["특별시", "광역시", "자치시", "자치도"].iter().any(|end| word.is.ends_with(end)))
            || (2..=5).contains(&count) && word.is.ends_with(['시', '군', '구', '읍', '면', '동', '도']) && !NO_KOREAN.contains(&word.is)
    };
    let mut start = at;
    while start > 0 && region(&words[start - 1]) && at - start < 5 {
        start -= 1;
    }
    let placed = start < at;
    let number = words.get(at + 1).filter(|word| house(word, 4))?;
    let mut end = at + 2;
    // "봉은사로 1번길 20"
    let mut sure = placed || length >= 4 || road.is.ends_with("대로");
    if is(words, end, &["번길", "길"]) && words.get(end + 1).is_some_and(|word| house(word, 4)) {
        (end, sure) = (end + 2, true);
    }
    if is(words, end, &["번지"]) {
        end += 1;
        sure = true;
    } else if words.get(end).is_some_and(|word| COUNTED.iter().any(|unit| word.is == *unit || !unit.is_ascii() && word.is.starts_with(unit) && word.end > word.start && words[end - 1].end == word.start)) {
        return None;
    }
    let after = words.get(end).filter(|word| word.start == words[end - 1].end && word.is.starts_with(is_hangul));
    let particle = after.is_none_or(|word| ["에서", "에", "로", "으로", "까지", "앞", "번지", "입니다", "이에요", "예요", "이야", "야", "인데", "와", "과", "은", "는"].contains(&word.is));
    if !particle || !sure || lot && !named && !(placed && (number.is.contains('-') || is(words, end - 1, &["번지"]))) {
        return None;
    }
    loop {
        let unit = end + usize::from(is(words, end, &[","]));
        if words.get(unit).is_some_and(|word| word.is.bytes().all(|b| b.is_ascii_digit())) && is(words, unit + 1, &["층", "호", "동"]) {
            end = unit + 2;
        } else {
            break;
        }
    }
    Some((start, end))
}

// For the apps.

/// `text`'s places as the apps get them: the words as they stand in it, and what the map is asked for.
pub fn of(text: &str) -> Vec<Value> {
    let text = own(text).unwrap_or_default();
    found(text).iter().map(|place| shown(text, place, &text[place.start..place.end])).collect()
}

/// The places of a translation. The map is asked for the original's words: the same numbers tell which.
pub fn of_translation(text: &str, original: &str) -> Vec<Value> {
    // Without its sign the quote can't be told from the words.
    let quoted = original.trim_start().starts_with('>');
    let (Some(text), Some(original)) = (own(text).filter(|own| !quoted || own.len() < text.len()), own(original)) else { return vec![] };
    let digits = |words: &str| words.chars().filter_map(|c| c.to_digit(10)).collect::<Vec<_>>();
    let (places, before) = (found(text), found(original));
    let mut rows = Vec::new();
    for place in &places {
        let words = &text[place.start..place.end];
        let same = |other: &&Place| digits(&original[other.start..other.end]) == digits(words);
        let only = || before.first().filter(|_| before.len() == 1 && places.len() == 1);
        let asked = before.iter().find(same).or_else(only).map_or(words, |other| &original[other.start..other.end]);
        rows.push(shown(text, place, asked));
    }
    rows
}

/// A message's own words, without the ones it answers: a place there is the other's. None where they can't be told apart.
fn own(mut text: &str) -> Option<&str> {
    while let Some((_, body)) = crate::store::quotes::split(text) {
        text = body;
    }
    (!text.trim_start().starts_with(['>', '＞'])).then_some(text)
}

/// Whether the place begins or ends inside a longer number or word: "1 Main Street" in "21 Main Street".
fn cut(text: &str, place: &Place) -> bool {
    let word = |c: char| c.is_numeric() || c.is_alphabetic() && !matches!(c, '\u{0e00}'..='\u{0eff}' | '\u{1100}'..='\u{11ff}' | '\u{3000}'..='\u{9fff}' | '\u{ac00}'..='\u{d7ff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..);
    let joined = |near: &mut dyn Iterator<Item = char>, edge: Option<char>| {
        let (one, two) = (near.next(), near.next());
        let number = |c: Option<char>| c.is_some_and(char::is_numeric);
        edge.is_some_and(word) && one.is_some_and(word) || number(edge) && number(two) && matches!(one, Some('.' | ',' | '/' | '-' | ':'))
    };
    let inside = &text[place.start..place.end];
    joined(&mut text[..place.start].chars().rev(), inside.chars().next()) || joined(&mut text[place.end..].chars(), inside.chars().next_back())
}

/// Only what is found again by its words, looked for from the start or after the place before it: that is what the apps do.
fn findable(text: &str, places: Vec<Place>) -> Vec<Place> {
    let mut kept: Vec<Place> = vec![];
    for place in places {
        let words = &text[place.start..place.end];
        let after = kept.last().map_or(0, |last| last.end);
        let again = |at: usize| kept.iter().any(|other| other.start == at && &text[other.start..other.end] == words);
        let first = text.find(words).unwrap_or(place.start);
        if !cut(text, &place) && (first == place.start || again(first)) && text[after..].find(words) == Some(place.start - after) {
            kept.push(place);
        }
    }
    kept
}

fn found(text: &str) -> Vec<Place> {
    // What is longer is a document. A hostile one must not hold up the chat.
    let text = &text[..(0..=text.len().min(16_000)).rev().find(|end| text.is_char_boundary(*end)).unwrap_or(0)];
    let mut links = Vec::new();
    if ["://", "www.", "WWW.", "@"].iter().any(|sign| text.contains(sign)) {
        let mut from = 0;
        while let Some((start, end, _)) = next_link(text, from) {
            links.push((start, end));
            from = end;
        }
    }
    findable(text, find(text, &links))
}

fn shown(text: &str, place: &Place, asked: &str) -> Value {
    let query = asked.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut row = json!({"text": &text[place.start..place.end], "query": query});
    if let Some((lat, lon)) = place.at {
        (row["lat"], row["lon"]) = (json!(lat), json!(lon));
    }
    row
}
