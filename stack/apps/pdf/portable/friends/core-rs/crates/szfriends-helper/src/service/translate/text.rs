//! What the library does with the words themselves: which language they are in, what no engine may touch, and whether a
//! translation can be trusted by itself.

use szfriends_core::presentation::text::hidden;

/// The languages offered, with the names the models know them by.
pub(super) const LANGUAGES: [(&str, &str); 16] = [
    ("en", "English"),
    ("zh-Hans", "Simplified Chinese"),
    ("zh-Hant", "Traditional Chinese"),
    ("fr", "French"),
    ("de", "German"),
    ("es", "Spanish"),
    ("it", "Italian"),
    ("pt", "Portuguese"),
    ("nl", "Dutch"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("ru", "Russian"),
    ("vi", "Vietnamese"),
    ("th", "Thai"),
    ("ar", "Arabic"),
    ("hi", "Hindi"),
];

pub(super) fn known(language: &str) -> Option<&'static str> {
    LANGUAGES.iter().find(|(code, _)| *code == language).map(|(code, _)| *code)
}

pub(super) fn name(language: &str) -> &'static str {
    LANGUAGES.iter().find(|(code, _)| *code == language).map_or("English", |(_, name)| name)
}

/// Who reads one reads the other: Chinese in either script is one language here.
pub(super) fn same(a: &str, b: &str) -> bool {
    let base = |l: &str| l.split('-').next().unwrap_or("").to_owned();
    base(a) == base(b)
}

/// Whether somebody who reads `to` reads this too: `en-US` for `en`, `zh-CN` for `zh-Hans`, but no other script.
pub(super) fn reads(language: &str, to: &str) -> bool {
    let (language, to) = (language.to_ascii_lowercase(), to.to_ascii_lowercase());
    let traditional = |l: &str| l.split('-').skip(1).find_map(|part| match part {
        "hant" => Some(true),
        "hans" => Some(false),
        _ => None,
    }).unwrap_or_else(|| l.split('-').any(|part| matches!(part, "tw" | "hk" | "mo")));
    same(&language, &to) && (!to.starts_with("zh") || traditional(&language) == traditional(&to))
}

/// Common short words of each language in Latin letters, in the order of a tie.
const WORDS: [(&str, &str); 8] = [
    ("en", "the be is are was to of and in that have it for not on with you do does this but we they will can please thanks thank yes hello hi what when where how there i'm it's don't my your our me from at or if so just ok good done send sent need see"),
    ("fr", "le la les un une des du de et est sont pas pour dans que qui sur avec vous nous je tu il elle ce cette ça au aux mais ou où merci bonjour salut oui non c'est j'ai d'accord demain quand comment très bien s'il plaît mon ma votre notre"),
    ("de", "der die das und ist sind nicht ein eine für mit auf ich du er sie wir ihr zu im den dem von auch aber danke bitte ja nein hallo wann wie wo heute morgen gut sehr kann haben"),
    ("es", "el la los las un una de y es son no por para con que en se yo tú usted nosotros gracias hola sí pero cuando cómo dónde muy bien está mañana hoy mi su nuestro"),
    ("it", "il lo la gli le un una di e è sono non per con che in si io tu noi voi grazie ciao sì ma quando come dove molto bene domani oggi mio suo nostro"),
    ("pt", "o a os as um uma de e é são não por para com que em se eu você nós obrigado obrigada olá sim mas quando como onde muito bem está amanhã hoje meu seu nosso"),
    ("nl", "de het een en is zijn niet voor met op ik jij je hij zij wij van ook maar dank bedankt alstublieft ja nee hallo wanneer hoe waar vandaag morgen goed heel kan hebben"),
    ("vi", "là và của không có được cho với tôi bạn anh chị em này đó cảm ơn xin chào khi nào ở đâu rất tốt ngày mai hôm nay"),
];
const TRADITIONAL: &str = "個們這來時會說對過還沒後開關話見樣點電問題東錢給讓麼嗎謝發貨單號錯誤壞長門車買賣請談應該實現測試樓鐘頭聽寫讀書學習國際為與從當動務區級總結線條顯";
const SIMPLIFIED: &str = "个们这来时会说对过还没后开关话见样点电问题东钱给让么吗谢发货单号错误坏长门车买卖请谈应该实现测试楼钟头听写读书学习国际为与从当动务区级总结线条显";

/// The language most of `text` is in; `None` when there is nothing to translate. Letters whose language can't be told
/// are English to a reader of another script (`to`), and left alone for one of the same.
pub(super) fn language(text: &str, to: &str) -> Option<&'static str> {
    let mut found = [("zh", 0usize), ("ja", 0), ("ko", 0), ("ru", 0), ("ar", 0), ("th", 0), ("hi", 0), ("latin", 0)];
    let (mut traditional, mut simplified) = (0, 0);
    for c in text.chars() {
        // A Chinese character says as much as a few letters.
        let (at, weight) = match c {
            '\u{4e00}'..='\u{9fff}' | '\u{3400}'..='\u{4dbf}' => (0, 3),
            '\u{3040}'..='\u{30ff}' => (1, 3),
            '\u{ac00}'..='\u{d7af}' => (2, 3),
            '\u{0400}'..='\u{04ff}' => (3, 1),
            '\u{0600}'..='\u{06ff}' => (4, 1),
            '\u{0e00}'..='\u{0e7f}' => (5, 1),
            '\u{0900}'..='\u{097f}' => (6, 1),
            c if c.is_alphabetic() && c < '\u{2000}' => (7, 1),
            _ => continue,
        };
        found[at].1 += weight;
        traditional += usize::from(TRADITIONAL.contains(c) && !SIMPLIFIED.contains(c));
        simplified += usize::from(SIMPLIFIED.contains(c) && !TRADITIONAL.contains(c));
    }
    // Japanese is written with Chinese characters among its own.
    if found[1].1 * 8 >= found[0].1 && found[1].1 > 0 {
        found[1].1 += found[0].1;
        found[0].1 = 0;
    }
    let (script, count) = found.into_iter().max_by_key(|(_, count)| *count)?;
    if count < 2 {
        return None;
    }
    match script {
        "zh" => Some(if traditional > simplified { "zh-Hant" } else { "zh-Hans" }),
        "latin" => latin(text).or_else(|| {
            let latin = ["zh", "ja", "ko", "ru", "ar", "th", "hi"].iter().all(|l| !same(l, to));
            (!latin).then_some("en")
        }),
        other => known(other),
    }
}

/// Whether there are Chinese characters in `text` that aren't Japanese: by the same measure as `language`.
pub(super) fn chinese(text: &str) -> bool {
    let count = |of: fn(char) -> bool| text.chars().filter(|c| of(*c)).count();
    let han = count(|c| matches!(c, '\u{4e00}'..='\u{9fff}' | '\u{3400}'..='\u{4dbf}'));
    let kana = count(|c| matches!(c, '\u{3040}'..='\u{30ff}'));
    han > 0 && (kana == 0 || kana * 8 < han)
}

fn latin(text: &str) -> Option<&'static str> {
    let text = text.to_lowercase().replace('’', "'");
    let mut scores = [0usize; WORDS.len()];
    for word in text.split(|c: char| !c.is_alphabetic() && c != '\'').filter(|w| !w.is_empty()) {
        for (score, (_, words)) in scores.iter_mut().zip(WORDS) {
            *score += 2 * usize::from(words.split(' ').any(|w| w == word));
        }
    }
    for c in text.chars() {
        let languages: &[&str] = match c {
            'ç' | 'œ' | 'ê' | 'è' | 'ù' | 'û' | 'î' => &["fr"],
            'ß' | 'ä' | 'ü' | 'ö' => &["de"],
            'ñ' | '¿' | '¡' => &["es"],
            'ã' | 'õ' => &["pt"],
            'ơ' | 'ư' | 'đ' | 'ạ' | 'ế' | 'ộ' | 'ả' => &["vi"],
            _ => continue,
        };
        for (score, (language, _)) in scores.iter_mut().zip(WORDS) {
            *score += usize::from(languages.contains(&language));
        }
    }
    let best = *scores.iter().max()?;
    let at = scores.iter().position(|s| *s == best).filter(|_| best > 0)?;
    Some(WORDS[at].0)
}

const OPEN: char = '⟦';

fn mark(n: usize) -> String {
    format!("{OPEN}{n}⟧")
}

/// `text` with links, addresses, @names and code replaced by numbered marks, and what they stand for.
pub(super) fn take_out(text: &str) -> (String, Vec<String>) {
    let chars: Vec<char> = text.chars().collect();
    let (mut out, mut parts) = (String::new(), Vec::<String>::new());
    let mut at = 0;
    while at < chars.len() {
        let begins = at == 0 || !(chars[at - 1].is_ascii_alphanumeric());
        match length(&chars[at..], begins) {
            0 => {
                out.push(chars[at]);
                at += 1;
            }
            n => {
                parts.push(chars[at..at + n].iter().collect());
                out += &mark(parts.len());
                at += n;
            }
        }
    }
    (out, parts)
}

/// `text`, in which `parts` stand as they are, with their marks instead: a translation nobody here asked for.
pub(super) fn marked(text: &str, parts: &[String]) -> String {
    let mut text = text.to_owned();
    if parts.iter().any(|part| part.starts_with(OPEN)) {
        return text; // it can't be told from a mark
    }
    let mut longest: Vec<usize> = (0..parts.len()).collect();
    longest.sort_by_key(|n| std::cmp::Reverse(parts[*n].len()));
    for n in longest {
        text = text.replacen(&parts[n], &mark(n + 1), 1);
    }
    text
}

/// How many characters at the start of `rest` no engine may touch.
fn length(rest: &[char], begins: bool) -> usize {
    let until = |from: usize, end: &str| {
        let end: Vec<char> = end.chars().collect();
        rest.get(from..)?.windows(end.len()).position(|w| w == end).map(|n| from + n + end.len())
    };
    let line = |n: &usize| !rest[..*n].contains(&'\n');
    let starts =
        |word: &str| word.chars().enumerate().all(|(i, c)| rest.get(i).is_some_and(|r| r.to_ascii_lowercase() == c));
    match rest[0] {
        OPEN => 1,
        // A mention shown as a link, whole; of another link only where it goes.
        '[' if rest.get(1) == Some(&'@') => until(1, "](").and_then(|n| until(n, ")")).filter(line).unwrap_or(0),
        ']' if rest.get(1) == Some(&'(') => until(1, ")").filter(line).unwrap_or(0),
        '`' if starts("```") => until(3, "```").unwrap_or(0),
        '`' => until(1, "`").filter(line).unwrap_or(0),
        '@' if begins => name_length(rest),
        c if begins && c.is_ascii_alphanumeric() => {
            if starts("http://") || starts("https://") || starts("www.") {
                let mut n =
                    rest.iter().take_while(|c| c.is_ascii() && !c.is_whitespace() && !"<>\"".contains(**c)).count();
                while ".,!?;:)'*_".contains(rest[n - 1]) {
                    n -= 1;
                }
                return n;
            }
            address_length(rest)
        }
        _ => 0,
    }
}

fn name_length(rest: &[char]) -> usize {
    let n = 1 + rest[1..].iter().take_while(|c| c.is_alphanumeric() || "_-.".contains(**c)).count();
    let han = rest[1..n].iter().any(|c| ('\u{3400}'..='\u{9fff}').contains(c));
    // Chinese has no space before what follows a name: only where one stands is it clear how long the name is.
    let clear = !han || rest.get(n).map_or(n <= 5, |c| c.is_whitespace());
    if n > 1 && n <= 40 && clear {
        n
    } else {
        0
    }
}

fn address_length(rest: &[char]) -> usize {
    let part = |from: usize, more: &str| {
        rest[from..].iter().take_while(|c| c.is_ascii_alphanumeric() || more.contains(**c)).count()
    };
    let name = part(0, "._%+-");
    if rest.get(name) != Some(&'@') {
        return 0;
    }
    let mut end = name + 1 + part(name + 1, ".-");
    while end > name + 1 && ".-".contains(rest[end - 1]) {
        end -= 1;
    }
    if rest[name + 1..end].contains(&'.') {
        end
    } else {
        0
    }
}

/// Whether `translated` lost signs around words that `said` hides until they are tapped. A line that has room for one text
/// says the original then, which still has them.
pub(super) fn uncovers(said: &str, translated: &str) -> bool {
    hidden(translated).len() < hidden(said).len()
}

/// `translated` as it may stand under `said`: where it lost signs around words that are hidden until they are tapped, nobody
/// knows any more which words those were, so all of it is hidden, line by line.
pub(super) fn covered(said: &str, translated: String) -> String {
    if !uncovers(said, &translated) {
        return translated;
    }
    // Between signs for code the others would be ordinary text.
    let plain = translated.replace('`', "").replace("||", "");
    let lines = plain.lines().map(|line| {
        let words = line.trim_end().trim_end_matches('|').trim_end();
        let start = words.len() - after_marks(words).trim_start_matches('|').trim_start().len();
        match &words[start..] {
            "" => words.to_owned(),
            rest => format!("{}||{rest}||", words[..start].trim_end_matches('|')),
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// A line without what makes it a quote, a heading or a point of a list.
fn after_marks(line: &str) -> &str {
    let rest = line.trim_start();
    if let Some(rest) = rest.strip_prefix('>') {
        return after_marks(rest);
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let signs = rest.bytes().take_while(|b| *b == b'#').count();
    let mark = match rest.as_bytes().first() {
        Some(b'-' | b'*' | b'+') => 1,
        Some(b'#') if signs <= 6 => signs,
        Some(b'0'..=b'9') if rest[digits..].starts_with(['.', ')']) => digits + 1,
        _ => return rest,
    };
    match rest[mark..].strip_prefix(' ') {
        Some(more) => after_marks(more),
        None => rest,
    }
}

/// The translation with everything back in its place, and whether the reader should see the original with it: a number
/// or something taken out is missing. `None` when it is no translation at all.
pub(super) fn put_back(source: &str, parts: &[String], translated: &str) -> Option<(String, bool)> {
    let mut text = translated.trim().to_owned();
    let long = source.chars().count() * 8 + 200;
    if text.is_empty() || text.chars().count() > long {
        return None;
    }
    let bare = |text: &str| (1..=parts.len()).fold(text.to_owned(), |text, n| text.replace(&mark(n), " "));
    let mut found = numbers(&bare(&text));
    let mut doubtful =
        !numbers(&bare(&spelled(source))).into_iter().all(|n| match found.iter().position(|f| *f == n) {
            Some(at) => {
                found.swap_remove(at);
                true
            }
            None => false,
        });
    doubtful |= uncovers(source, &text);
    // From the last: what was taken out may look like a mark itself.
    for (n, part) in parts.iter().enumerate().rev() {
        let mark = mark(n + 1);
        doubtful |= text.matches(&mark).count() != 1;
        text = text.replace(&mark, part);
    }
    Some((text, doubtful))
}

/// `text` with Chinese decimals in digits: 一点八伏 is 1.8. A time of day, 三点二十, stays as it is.
fn spelled(text: &str) -> String {
    let digit =
        |c: &char| Some("零一二三四五六七八九".chars().position(|d| d == *c)? as u32).or((*c == '〇').then_some(0));
    let chars: Vec<char> = text.chars().collect();
    let (mut out, mut at) = (String::new(), 0);
    while at < chars.len() {
        let after = chars.get(at + 2..).unwrap_or_default();
        let n = after.iter().take_while(|c| digit(c).is_some()).count();
        let whole = digit(&chars[at]).filter(|_| at == 0 || !"十百千万".contains(chars[at - 1]));
        let time = after.get(n).is_some_and(|c| "十分刻半".contains(*c));
        match whole.filter(|_| chars.get(at + 1) == Some(&'点') && n > 0 && !time) {
            Some(whole) => {
                out += &format!("{whole}.");
                out.extend(after[..n].iter().filter_map(|c| char::from_digit(digit(c)?, 10)));
                at += 2 + n;
            }
            None => {
                out.push(chars[at]);
                at += 1;
            }
        }
    }
    out
}

/// The digits of each number, without how they are grouped. A month may be a word on the other side.
fn numbers(text: &str) -> Vec<String> {
    let chars: Vec<char> = text
        .chars()
        .map(|c| match c {
            '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
            c => c,
        })
        .collect();
    let (mut all, mut at) = (Vec::new(), 0);
    while at < chars.len() {
        let mut digits = String::new();
        while let Some(c) = chars.get(at) {
            let joins = ".,".contains(*c) && !digits.is_empty() && chars.get(at + 1).is_some_and(char::is_ascii_digit);
            match c.is_ascii_digit() {
                true => digits.push(*c),
                false if joins => {}
                false => break,
            }
            at += 1;
        }
        if !digits.is_empty() && chars.get(at) != Some(&'月') {
            all.push(digits);
        }
        at += 1;
    }
    all
}
