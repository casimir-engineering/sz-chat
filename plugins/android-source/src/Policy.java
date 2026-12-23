package app.shenzhen.source;

import java.text.Normalizer;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.regex.Pattern;

/** No message body, notification key or contact is kept for deduplication. */
final class Policy {
    private static final Pattern REDACTED = Pattern.compile(
        "(?iu)(?:\\b(?:password|passcode|pin|otp|secret|token|recovery|login|authenticat\\p{L}*|verification|"
        + "verify|code|security|sensitive|hidden|redacted|unlock|passwort|kennwort|mot de passe|"
        + "contraseña|código|codice|пароль|код|masqué\\p{L}*)\\b|"
        + "one[\\s-]?time|two[\\s-]?factor|sign[\\s-]?in|[2m]fa\\b|api[\\s_-]?key|private[\\s_-]?key|"
        + "验证码|驗證碼|密码|密碼|認証|確認コード|인증|비밀번호|كلمة المرور|رمز|कोड|隐藏|隱藏|"
        + "sk-[a-z0-9]|bearer\\s|(?:^|[^\\p{N}])(?:\\p{N}[ .-]?){4}|[a-z0-9_+/=-]{28,}|[*•●]{3,})");
    private static final Pattern HIDDEN = Pattern.compile(
        "(?iu)(?:you have )?(?:a |an |[0-9]+ )?(?:new |private |encrypted |unread |incoming )?(?:messages?|notifications?)[.!… ]*"
        + "|(?:content|message|preview) (?:unavailable|not shown)|(?:tap|open).* to (?:open|view|read).*|message received|新消息|新訊息");

    private static final Pattern SHORT_CODE = Pattern.compile(
        "(?<![A-Za-z0-9])(?=[A-Za-z0-9]{4,12}(?![A-Za-z0-9]))(?=[A-Za-z0-9]*[0-9])[A-Z0-9]{4,12}(?![A-Za-z0-9])");

    static boolean text(String value, int limit) {
        if (value == null || value.length() > limit * 2 || value.trim().isEmpty()
                || value.codePointCount(0, value.length()) > limit) return false;
        for (int i = 0; i < value.length();) {
            int c = value.codePointAt(i);
            if (Character.getType(c) == Character.LINE_SEPARATOR || Character.getType(c) == Character.PARAGRAPH_SEPARATOR
                    || Character.getType(c) == Character.SURROGATE || Character.getType(c) == Character.FORMAT
                    || (Character.isISOControl(c) && (limit == 120 || (c != '\n' && c != '\t')))) return false;
            i += Character.charCount(c);
        }
        String normalized = Normalizer.normalize(value.trim(), Normalizer.Form.NFKC);
        return !REDACTED.matcher(normalized).find() && !SHORT_CODE.matcher(normalized).find()
            && !HIDDEN.matcher(normalized).matches();
    }

    static final long DAY = 86_400_000L;

    static boolean accepts(long since, long now, long posted, long sent, String title,
                           String sender, String message, String visible) {
        return accepts(since, now, posted, sent, title, sender, message, visible, false);
    }

    static boolean accepts(long since, long now, long posted, long sent, String title,
                           String sender, String message, String visible, boolean importing) {
        long earliest = importing ? now - DAY : Math.max(since, now - 300_000);
        return posted >= earliest && sent >= earliest && sent <= now + 30_000 && visible(title, sender, message, visible);
    }

    static boolean visible(String title, String sender, String message, String visible) {
        return text(title, 120) && text(sender, 120) &&
            text(message, 3000) && text(visible, 3200) &&
            (visible.equals(message) || visible.endsWith(": " + message));
    }

    static final class Recent {
        private final Map<String, Boolean> ids = new LinkedHashMap<String, Boolean>() {
            @Override protected boolean removeEldestEntry(Map.Entry<String, Boolean> first) { return size() > 1024; }
        };
        boolean first(String id) { return ids.put(id, true) == null; }
    }
}
