package org.telegram.friends

// Adapted from SZ Launcher Sky.kt and Api.kt. No GPS, storage or network calls.
import java.util.TimeZone
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.asin
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.sin

data class SkyColors(
    val top: Int,
    val horizon: Int,
    val ink: Int,
    val ink2: Int,
    val rule: Int,
    val accent: Int,
    /** true once labels are light on a dark sky. */
    val dark: Boolean,
)

/** t: 0 = full day, 1 = full night. evening: true on the sunset ramp, false on the sunrise ramp. */
data class SkyMoment(val t: Float, val evening: Boolean)

/** name: English, also the stored id of the city. nameZh: Simplified Chinese, empty when not known. */
data class City(val name: String, val zoneId: String, val lat: Double, val lon: Double, val nameZh: String = "") {
    /** The name to show: Chinese when the phone is in Chinese and we have it. */
    fun label(chinese: Boolean): String = if (chinese && nameZh.isNotEmpty()) nameZh else name
}

/**
 * The sky behind the home screen: Pengtou's sunset (DUSK) and sunrise (DAWN) ramps, the sun's height that picks a
 * moment on them, and the cities whose sun the clock follows.
 */
object Sky {
    /** Where ink and ground change sides: instant between FLIP and FLIP + 0.001, never rested on in between. */
    private const val FLIP = 0.56f
    private const val FLIP_END = 0.561f

    // Pengtou web/src/sky.ts, as data. Per stop: t, sky top, horizon, ink, ink-2, rule, accent (ARGB).
    // One difference: at t = 1 the sky top and horizon are pure black, not Pengtou's charcoal.
    private val DUSK = Ramp(
        0f, 0xffffffff, 0xffffffff, 0xff1b1b1c, 0xff55575c, 0x17111214, 0xff2c5cc5,
        0.2f, 0xfffbf6f7, 0xffffe3d1, 0xff1b1b1c, 0xff4f4f58, 0x171a1622, 0xff2c5cc5,
        0.38f, 0xffe9e2fb, 0xffffc7a3, 0xff1a1a22, 0xff42414f, 0x1c1b1638, 0xff3847b8,
        0.5f, 0xffc9bff4, 0xfffbac80, 0xff17162a, 0xff302e42, 0x241a1540, 0xff30309c,
        0.56f, 0xffb1a6ec, 0xfff59a72, 0xff141326, 0xff232136, 0x2b191440, 0xff27237e,
        0.561f, 0xff46479a, 0xff874a63, 0xfff4f4fa, 0xffdcdcec, 0x21e6e4ff, 0xfffbd8c4,
        0.72f, 0xff262b6b, 0xff4d386b, 0xffeeeef6, 0xffc9cade, 0x17e4e4ff, 0xffd9c6f3,
        0.87f, 0xff1b1f3e, 0xff282845, 0xffe9e9f0, 0xffbdbecc, 0x17eeeeff, 0xffb0c3f5,
        1f, 0xff000000, 0xff000000, 0xffe6e6e6, 0xffb5b5b5, 0x17ffffff, 0xff9bbaf5,
    )
    private val DAWN = Ramp(
        0f, 0xffffffff, 0xffffffff, 0xff1b1b1c, 0xff55575c, 0x17111214, 0xff2c5cc5,
        0.16f, 0xfff8f8fe, 0xfffff0e9, 0xff1b1b1c, 0xff4f5059, 0x1716182a, 0xff2c5cc5,
        0.32f, 0xffe8e9fc, 0xffffdcd0, 0xff1a1a22, 0xff42434f, 0x1c171a3a, 0xff3549b8,
        0.46f, 0xffcdcbf6, 0xfffbbcbb, 0xff16172a, 0xff2f3044, 0x24161842, 0xff2e339c,
        0.56f, 0xffb3b0ee, 0xfff3a2ae, 0xff131428, 0xff222338, 0x2b151742, 0xff252880,
        0.561f, 0xff3f4a9c, 0xff7c4a72, 0xfff4f5fa, 0xffdcdeec, 0x21e4e6ff, 0xfffbd3d3,
        0.72f, 0xff222e6a, 0xff463a6c, 0xffeeeff6, 0xffc8cbde, 0x17e4e6ff, 0xffd3c9f5,
        0.87f, 0xff1a2040, 0xff252a48, 0xffe9e9f0, 0xffbcbecc, 0x17eeeeff, 0xffb0c3f5,
        1f, 0xff000000, 0xff000000, 0xffe6e6e6, 0xffb5b5b5, 0x17ffffff, 0xff9bbaf5,
    )

    /** Colours of the moment t on the sunset (evening) or sunrise ramp, mixed in linear RGB, alpha linearly. */
    fun colors(t: Float, evening: Boolean): SkyColors {
        var x = if (t.isNaN()) 0f else t.coerceIn(0f, 1f)
        if (x > FLIP && x < FLIP_END) x = FLIP_END
        val r = if (evening) DUSK else DAWN
        var i = 0
        while (i < r.t.size - 2 && x > r.t[i + 1]) i++
        val k = ((x - r.t[i]) / (r.t[i + 1] - r.t[i])).coerceIn(0f, 1f)
        return SkyColors(
            top = r.mix(i, 0, k), horizon = r.mix(i, 1, k), ink = r.mix(i, 2, k),
            ink2 = r.mix(i, 3, k), rule = r.mix(i, 4, k), accent = r.mix(i, 5, k),
            dark = x > FLIP,
        )
    }

    /** Where the sky is now, from the sun's height at this place. */
    fun moment(nowMs: Long, lat: Double, lon: Double): SkyMoment {
        val alt = sunAltitude(nowMs, lat, lon)
        val later = sunAltitude(nowMs + 10 * MINUTE, lat, lon)
        return SkyMoment(tOf(alt), later < alt)
    }

    /**
     * When moment() next changes visibly (ms since the epoch): the caller redraws then, not before.
     * In dusk and dawn that is the next whole minute; in full day or full night, the minute the next dusk or dawn
     * starts.
     */
    fun nextChange(nowMs: Long, lat: Double, lon: Double): Long {
        val nextMinute = (nowMs / MINUTE + 1) * MINUTE
        val t = tOf(sunAltitude(nowMs, lat, lon))
        if (t > 0f && t < 1f) return nextMinute
        val day = t <= 0f
        fun changed(ms: Long): Boolean {
            val a = sunAltitude(ms, lat, lon)
            return if (day) a < DAY_ALT else a > NIGHT_ALT
        }
        var a = nowMs
        val end = nowMs + 2 * DAY
        while (a < end) {
            var b = a + 5 * MINUTE
            if (changed(b)) {
                while (b - a > 1000) {
                    val m = (a + b) / 2
                    if (changed(m)) b = m else a = m
                }
                return maxOf(nextMinute, (b + MINUTE - 1) / MINUTE * MINUTE)
            }
            a = b
        }
        return end // polar day or night: nothing changes for days
    }

    // ---- the sun (SunCalc's formulas, as Pengtou) --------------------------------------------------------------

    private const val MINUTE = 60_000L
    private const val DAY = 86_400_000L
    private const val DAY_ALT = 6.0
    private const val NIGHT_ALT = -8.0
    private const val RAD = PI / 180
    private const val OBLIQ = RAD * 23.4397

    private fun tOf(alt: Double): Float = ((DAY_ALT - alt) / (DAY_ALT - NIGHT_ALT)).coerceIn(0.0, 1.0).toFloat()

    /** Height of the sun's centre above the horizon in degrees, without refraction. */
    internal fun sunAltitude(ms: Long, lat: Double, lon: Double): Double {
        val d = ms / DAY.toDouble() - 0.5 + 2440588 - 2451545
        val m = RAD * (357.5291 + 0.98560028 * d)
        val c = RAD * (1.9148 * sin(m) + 0.02 * sin(2 * m) + 0.0003 * sin(3 * m))
        val l = m + c + RAD * 102.9372 + PI
        val dec = asin(sin(OBLIQ) * sin(l))
        val ra = atan2(sin(l) * cos(OBLIQ), cos(l))
        val h = RAD * (280.16 + 360.9856235 * d) + RAD * lon - ra
        val phi = RAD * lat
        return asin(sin(phi) * sin(dec) + cos(phi) * cos(dec) * cos(h)) / RAD
    }

    // ---- cities ------------------------------------------------------------------------------------------------

    /** Cities offered for the clock, each with the place used for its sun. Zone ids known to every Android. */
    val cities: List<City> = listOf(
        City("Shenzhen", "Asia/Shanghai", 22.54, 114.06, "深圳"),
        City("Beijing", "Asia/Shanghai", 39.90, 116.41, "北京"),
        City("Shanghai", "Asia/Shanghai", 31.23, 121.47, "上海"),
        City("Guangzhou", "Asia/Shanghai", 23.13, 113.26, "广州"),
        City("Chengdu", "Asia/Shanghai", 30.57, 104.07, "成都"),
        City("Hong Kong", "Asia/Hong_Kong", 22.32, 114.17, "香港"),
        City("Macau", "Asia/Macau", 22.20, 113.55, "澳门"),
        City("Taipei", "Asia/Taipei", 25.03, 121.57, "台北"),
        City("Urumqi", "Asia/Urumqi", 43.83, 87.62, "乌鲁木齐"),
        City("Tokyo", "Asia/Tokyo", 35.68, 139.69, "东京"),
        City("Osaka", "Asia/Tokyo", 34.69, 135.50, "大阪"),
        City("Seoul", "Asia/Seoul", 37.57, 126.98, "首尔"),
        City("Pyongyang", "Asia/Pyongyang", 39.04, 125.76, "平壤"),
        City("Ulaanbaatar", "Asia/Ulaanbaatar", 47.89, 106.91, "乌兰巴托"),
        City("Singapore", "Asia/Singapore", 1.35, 103.82, "新加坡"),
        City("Kuala Lumpur", "Asia/Kuala_Lumpur", 3.14, 101.69, "吉隆坡"),
        City("Bangkok", "Asia/Bangkok", 13.76, 100.50, "曼谷"),
        City("Ho Chi Minh City", "Asia/Ho_Chi_Minh", 10.82, 106.63, "胡志明市"),
        City("Hanoi", "Asia/Ho_Chi_Minh", 21.03, 105.85, "河内"),
        City("Phnom Penh", "Asia/Phnom_Penh", 11.56, 104.92, "金边"),
        City("Vientiane", "Asia/Vientiane", 17.98, 102.63, "万象"),
        City("Yangon", "Asia/Yangon", 16.87, 96.20, "仰光"),
        City("Jakarta", "Asia/Jakarta", -6.21, 106.85, "雅加达"),
        City("Bali", "Asia/Makassar", -8.65, 115.22, "巴厘岛"),
        City("Jayapura", "Asia/Jayapura", -2.53, 140.72, "查亚普拉"),
        City("Manila", "Asia/Manila", 14.60, 120.98, "马尼拉"),
        City("Brunei", "Asia/Brunei", 4.89, 114.94, "文莱"),
        City("Dili", "Asia/Dili", -8.56, 125.57, "帝力"),
        City("Mumbai", "Asia/Kolkata", 19.08, 72.88, "孟买"),
        City("Delhi", "Asia/Kolkata", 28.61, 77.21, "德里"),
        City("Bangalore", "Asia/Kolkata", 12.97, 77.59, "班加罗尔"),
        City("Kolkata", "Asia/Kolkata", 22.57, 88.36, "加尔各答"),
        City("Karachi", "Asia/Karachi", 24.86, 67.01, "卡拉奇"),
        City("Lahore", "Asia/Karachi", 31.55, 74.34, "拉合尔"),
        City("Dhaka", "Asia/Dhaka", 23.81, 90.41, "达卡"),
        City("Kathmandu", "Asia/Kathmandu", 27.72, 85.32, "加德满都"),
        City("Thimphu", "Asia/Thimphu", 27.47, 89.64, "廷布"),
        City("Colombo", "Asia/Colombo", 6.93, 79.86, "科伦坡"),
        City("Malé", "Indian/Maldives", 4.18, 73.51, "马累"),
        City("Kabul", "Asia/Kabul", 34.56, 69.21, "喀布尔"),
        City("Tashkent", "Asia/Tashkent", 41.30, 69.24, "塔什干"),
        City("Almaty", "Asia/Almaty", 43.24, 76.89, "阿拉木图"),
        City("Astana", "Asia/Almaty", 51.17, 71.45, "阿斯塔纳"),
        City("Bishkek", "Asia/Bishkek", 42.87, 74.59, "比什凯克"),
        City("Dushanbe", "Asia/Dushanbe", 38.56, 68.79, "杜尚别"),
        City("Ashgabat", "Asia/Ashgabat", 37.96, 58.33, "阿什哈巴德"),
        City("Tehran", "Asia/Tehran", 35.69, 51.39, "德黑兰"),
        City("Dubai", "Asia/Dubai", 25.20, 55.27, "迪拜"),
        City("Abu Dhabi", "Asia/Dubai", 24.45, 54.38, "阿布扎比"),
        City("Muscat", "Asia/Muscat", 23.59, 58.41, "马斯喀特"),
        City("Doha", "Asia/Qatar", 25.29, 51.53, "多哈"),
        City("Manama", "Asia/Bahrain", 26.23, 50.59, "麦纳麦"),
        City("Kuwait City", "Asia/Kuwait", 29.38, 47.99, "科威特城"),
        City("Riyadh", "Asia/Riyadh", 24.71, 46.68, "利雅得"),
        City("Jeddah", "Asia/Riyadh", 21.49, 39.19, "吉达"),
        City("Baghdad", "Asia/Baghdad", 33.31, 44.36, "巴格达"),
        City("Baku", "Asia/Baku", 40.41, 49.87, "巴库"),
        City("Tbilisi", "Asia/Tbilisi", 41.72, 44.79, "第比利斯"),
        City("Yerevan", "Asia/Yerevan", 40.18, 44.51, "埃里温"),
        City("Amman", "Asia/Amman", 31.95, 35.93, "安曼"),
        City("Damascus", "Asia/Damascus", 33.51, 36.29, "大马士革"),
        City("Beirut", "Asia/Beirut", 33.89, 35.50, "贝鲁特"),
        City("Jerusalem", "Asia/Jerusalem", 31.77, 35.21, "耶路撒冷"),
        City("Tel Aviv", "Asia/Jerusalem", 32.09, 34.78, "特拉维夫"),
        City("Sana'a", "Asia/Aden", 15.37, 44.19, "萨那"),
        City("Nicosia", "Asia/Nicosia", 35.19, 33.38, "尼科西亚"),
        City("Istanbul", "Europe/Istanbul", 41.01, 28.98, "伊斯坦布尔"),
        City("Ankara", "Europe/Istanbul", 39.93, 32.86, "安卡拉"),
        City("Moscow", "Europe/Moscow", 55.76, 37.62, "莫斯科"),
        City("Saint Petersburg", "Europe/Moscow", 59.93, 30.34, "圣彼得堡"),
        City("Yekaterinburg", "Asia/Yekaterinburg", 56.84, 60.61, "叶卡捷琳堡"),
        City("Novosibirsk", "Asia/Novosibirsk", 55.01, 82.93, "新西伯利亚"),
        City("Krasnoyarsk", "Asia/Krasnoyarsk", 56.01, 92.85, "克拉斯诺亚尔斯克"),
        City("Irkutsk", "Asia/Irkutsk", 52.29, 104.28, "伊尔库茨克"),
        City("Vladivostok", "Asia/Vladivostok", 43.12, 131.89, "符拉迪沃斯托克"),
        City("Kaliningrad", "Europe/Kaliningrad", 54.71, 20.51, "加里宁格勒"),
        City("Minsk", "Europe/Minsk", 53.90, 27.56, "明斯克"),
        City("Kyiv", "Europe/Kiev", 50.45, 30.52, "基辅"),
        City("Chisinau", "Europe/Chisinau", 47.01, 28.86, "基希讷乌"),
        City("Bucharest", "Europe/Bucharest", 44.43, 26.10, "布加勒斯特"),
        City("Sofia", "Europe/Sofia", 42.70, 23.32, "索非亚"),
        City("Athens", "Europe/Athens", 37.98, 23.73, "雅典"),
        City("Helsinki", "Europe/Helsinki", 60.17, 24.94, "赫尔辛基"),
        City("Tallinn", "Europe/Tallinn", 59.44, 24.75, "塔林"),
        City("Riga", "Europe/Riga", 56.95, 24.11, "里加"),
        City("Vilnius", "Europe/Vilnius", 54.69, 25.28, "维尔纽斯"),
        City("Warsaw", "Europe/Warsaw", 52.23, 21.01, "华沙"),
        City("Prague", "Europe/Prague", 50.08, 14.44, "布拉格"),
        City("Vienna", "Europe/Vienna", 48.21, 16.37, "维也纳"),
        City("Budapest", "Europe/Budapest", 47.50, 19.04, "布达佩斯"),
        City("Bratislava", "Europe/Bratislava", 48.15, 17.11, "布拉迪斯拉发"),
        City("Belgrade", "Europe/Belgrade", 44.79, 20.45, "贝尔格莱德"),
        City("Zagreb", "Europe/Zagreb", 45.81, 15.98, "萨格勒布"),
        City("Berlin", "Europe/Berlin", 52.52, 13.40, "柏林"),
        City("Munich", "Europe/Berlin", 48.14, 11.58, "慕尼黑"),
        City("Zurich", "Europe/Zurich", 47.38, 8.54, "苏黎世"),
        City("Rome", "Europe/Rome", 41.90, 12.50, "罗马"),
        City("Milan", "Europe/Rome", 45.46, 9.19, "米兰"),
        City("Paris", "Europe/Paris", 48.86, 2.35, "巴黎"),
        City("Brussels", "Europe/Brussels", 50.85, 4.35, "布鲁塞尔"),
        City("Amsterdam", "Europe/Amsterdam", 52.37, 4.90, "阿姆斯特丹"),
        City("Luxembourg", "Europe/Luxembourg", 49.61, 6.13, "卢森堡"),
        City("Copenhagen", "Europe/Copenhagen", 55.68, 12.57, "哥本哈根"),
        City("Oslo", "Europe/Oslo", 59.91, 10.75, "奥斯陆"),
        City("Stockholm", "Europe/Stockholm", 59.33, 18.07, "斯德哥尔摩"),
        City("Madrid", "Europe/Madrid", 40.42, -3.70, "马德里"),
        City("Barcelona", "Europe/Madrid", 41.39, 2.17, "巴塞罗那"),
        City("Valletta", "Europe/Malta", 35.90, 14.51, "瓦莱塔"),
        City("London", "Europe/London", 51.51, -0.13, "伦敦"),
        City("Lisbon", "Europe/Lisbon", 38.72, -9.14, "里斯本"),
        City("Dublin", "Europe/Dublin", 53.35, -6.26, "都柏林"),
        City("Reykjavik", "Atlantic/Reykjavik", 64.15, -21.94, "雷克雅未克"),
        City("Azores", "Atlantic/Azores", 37.74, -25.67, "亚速尔群岛"),
        City("Canary Islands", "Atlantic/Canary", 28.12, -15.43, "加那利群岛"),
        City("Cape Verde", "Atlantic/Cape_Verde", 14.93, -23.51, "佛得角"),
        City("Cairo", "Africa/Cairo", 30.04, 31.24, "开罗"),
        City("Khartoum", "Africa/Khartoum", 15.50, 32.56, "喀土穆"),
        City("Tripoli", "Africa/Tripoli", 32.89, 13.19, "的黎波里"),
        City("Tunis", "Africa/Tunis", 36.81, 10.18, "突尼斯"),
        City("Algiers", "Africa/Algiers", 36.75, 3.06, "阿尔及尔"),
        City("Casablanca", "Africa/Casablanca", 33.57, -7.59, "卡萨布兰卡"),
        City("Dakar", "Africa/Dakar", 14.72, -17.47, "达喀尔"),
        City("Abidjan", "Africa/Abidjan", 5.36, -4.01, "阿比让"),
        City("Accra", "Africa/Accra", 5.60, -0.19, "阿克拉"),
        City("Lagos", "Africa/Lagos", 6.52, 3.38, "拉各斯"),
        City("Kinshasa", "Africa/Kinshasa", -4.44, 15.27, "金沙萨"),
        City("Luanda", "Africa/Luanda", -8.84, 13.23, "罗安达"),
        City("Addis Ababa", "Africa/Addis_Ababa", 9.03, 38.74, "亚的斯亚贝巴"),
        City("Nairobi", "Africa/Nairobi", -1.29, 36.82, "内罗毕"),
        City("Dar es Salaam", "Africa/Dar_es_Salaam", -6.79, 39.21, "达累斯萨拉姆"),
        City("Kampala", "Africa/Kampala", 0.35, 32.58, "坎帕拉"),
        City("Kigali", "Africa/Kigali", -1.95, 30.06, "基加利"),
        City("Lusaka", "Africa/Lusaka", -15.39, 28.32, "卢萨卡"),
        City("Harare", "Africa/Harare", -17.83, 31.05, "哈拉雷"),
        City("Maputo", "Africa/Maputo", -25.97, 32.57, "马普托"),
        City("Johannesburg", "Africa/Johannesburg", -26.20, 28.05, "约翰内斯堡"),
        City("Cape Town", "Africa/Johannesburg", -33.92, 18.42, "开普敦"),
        City("Windhoek", "Africa/Windhoek", -22.56, 17.08, "温得和克"),
        City("Antananarivo", "Indian/Antananarivo", -18.88, 47.51, "塔那那利佛"),
        City("Mauritius", "Indian/Mauritius", -20.16, 57.50, "毛里求斯"),
        City("Réunion", "Indian/Reunion", -20.88, 55.45, "留尼汪"),
        City("New York", "America/New_York", 40.71, -74.01, "纽约"),
        City("Washington", "America/New_York", 38.91, -77.04, "华盛顿"),
        City("Boston", "America/New_York", 42.36, -71.06, "波士顿"),
        City("Miami", "America/New_York", 25.76, -80.19, "迈阿密"),
        City("Atlanta", "America/New_York", 33.75, -84.39, "亚特兰大"),
        City("Detroit", "America/Detroit", 42.33, -83.05, "底特律"),
        City("Toronto", "America/Toronto", 43.65, -79.38, "多伦多"),
        City("Montreal", "America/Toronto", 45.50, -73.57, "蒙特利尔"),
        City("Chicago", "America/Chicago", 41.88, -87.63, "芝加哥"),
        City("Houston", "America/Chicago", 29.76, -95.37, "休斯敦"),
        City("Dallas", "America/Chicago", 32.78, -96.80, "达拉斯"),
        City("Winnipeg", "America/Winnipeg", 49.90, -97.14, "温尼伯"),
        City("Mexico City", "America/Mexico_City", 19.43, -99.13, "墨西哥城"),
        City("Monterrey", "America/Monterrey", 25.69, -100.32, "蒙特雷"),
        City("Denver", "America/Denver", 39.74, -104.99, "丹佛"),
        City("Phoenix", "America/Phoenix", 33.45, -112.07, "菲尼克斯"),
        City("Calgary", "America/Edmonton", 51.05, -114.07, "卡尔加里"),
        City("Los Angeles", "America/Los_Angeles", 34.05, -118.24, "洛杉矶"),
        City("San Francisco", "America/Los_Angeles", 37.77, -122.42, "旧金山"),
        City("Seattle", "America/Los_Angeles", 47.61, -122.33, "西雅图"),
        City("Vancouver", "America/Vancouver", 49.28, -123.12, "温哥华"),
        City("Tijuana", "America/Tijuana", 32.51, -117.04, "蒂华纳"),
        City("Anchorage", "America/Anchorage", 61.22, -149.90, "安克雷奇"),
        City("Honolulu", "Pacific/Honolulu", 21.31, -157.86, "檀香山"),
        City("Halifax", "America/Halifax", 44.65, -63.58, "哈利法克斯"),
        City("St. John's", "America/St_Johns", 47.56, -52.71, "圣约翰斯"),
        City("Nuuk", "America/Godthab", 64.18, -51.69, "努克"),
        City("Havana", "America/Havana", 23.11, -82.37, "哈瓦那"),
        City("Kingston", "America/Jamaica", 18.02, -76.80, "金斯敦"),
        City("Santo Domingo", "America/Santo_Domingo", 18.49, -69.93, "圣多明各"),
        City("San Juan", "America/Puerto_Rico", 18.47, -66.11, "圣胡安"),
        City("Port-au-Prince", "America/Port-au-Prince", 18.59, -72.31, "太子港"),
        City("Guatemala City", "America/Guatemala", 14.63, -90.51, "危地马拉城"),
        City("San Salvador", "America/El_Salvador", 13.69, -89.22, "圣萨尔瓦多"),
        City("Tegucigalpa", "America/Tegucigalpa", 14.07, -87.19, "特古西加尔巴"),
        City("Managua", "America/Managua", 12.11, -86.24, "马那瓜"),
        City("San José", "America/Costa_Rica", 9.93, -84.08, "圣何塞"),
        City("Panama City", "America/Panama", 8.98, -79.52, "巴拿马城"),
        City("Bogotá", "America/Bogota", 4.71, -74.07, "波哥大"),
        City("Caracas", "America/Caracas", 10.48, -66.90, "加拉加斯"),
        City("Quito", "America/Guayaquil", -0.18, -78.47, "基多"),
        City("Lima", "America/Lima", -12.05, -77.04, "利马"),
        City("La Paz", "America/La_Paz", -16.49, -68.12, "拉巴斯"),
        City("Santiago", "America/Santiago", -33.45, -70.67, "圣地亚哥"),
        City("Buenos Aires", "America/Argentina/Buenos_Aires", -34.60, -58.38, "布宜诺斯艾利斯"),
        City("Montevideo", "America/Montevideo", -34.90, -56.16, "蒙得维的亚"),
        City("Asunción", "America/Asuncion", -25.26, -57.58, "亚松森"),
        City("São Paulo", "America/Sao_Paulo", -23.55, -46.63, "圣保罗"),
        City("Rio de Janeiro", "America/Sao_Paulo", -22.91, -43.17, "里约热内卢"),
        City("Manaus", "America/Manaus", -3.12, -60.02, "马瑙斯"),
        City("Recife", "America/Recife", -8.05, -34.88, "累西腓"),
        City("Sydney", "Australia/Sydney", -33.87, 151.21, "悉尼"),
        City("Melbourne", "Australia/Melbourne", -37.81, 144.96, "墨尔本"),
        City("Brisbane", "Australia/Brisbane", -27.47, 153.03, "布里斯班"),
        City("Adelaide", "Australia/Adelaide", -34.93, 138.60, "阿德莱德"),
        City("Darwin", "Australia/Darwin", -12.46, 130.84, "达尔文"),
        City("Perth", "Australia/Perth", -31.95, 115.86, "珀斯"),
        City("Hobart", "Australia/Hobart", -42.88, 147.33, "霍巴特"),
        City("Auckland", "Pacific/Auckland", -36.85, 174.76, "奥克兰"),
        City("Port Moresby", "Pacific/Port_Moresby", -9.44, 147.18, "莫尔兹比港"),
        City("Nouméa", "Pacific/Noumea", -22.28, 166.46, "努美阿"),
        City("Suva", "Pacific/Fiji", -18.14, 178.44, "苏瓦"),
        City("Apia", "Pacific/Apia", -13.83, -171.76, "阿皮亚"),
        City("Nuku'alofa", "Pacific/Tongatapu", -21.14, -175.20, "努库阿洛法"),
        City("Tahiti", "Pacific/Tahiti", -17.54, -149.57, "塔希提"),
        City("Guam", "Pacific/Guam", 13.44, 144.79, "关岛"),
        City("Kiritimati", "Pacific/Kiritimati", 1.87, -157.43, "圣诞岛"),
    )

    @Volatile private var canon: Array<String>? = null

    private fun regionOf(id: String): String = try { android.icu.util.TimeZone.getRegion(id) } catch (_: IllegalArgumentException) { "001" }

    private fun canonical(id: String): String = android.icu.util.TimeZone.getCanonicalID(id) ?: id

    /** The city of the phone's own time zone, for the sun without a position permission; else the nearest sensible one. */
    fun cityFor(zone: TimeZone): City {
        cities.firstOrNull { it.zoneId == zone.id }?.let { return it }
        val ids = canon ?: Array(cities.size) { canonical(cities[it].zoneId) }.also { canon = it }
        val id = canonical(zone.id)
        ids.indexOf(id).let { if (it >= 0) return cities[it] }
        // A zone not in the list: the nearest offset from UTC, in the same country or part of the world if possible.
        val region = id.substringBefore('/')
        val country = regionOf(id)
        val raw = zone.rawOffset / 60_000
        var best = cities[0]
        var bestScore = Int.MAX_VALUE
        for (c in cities) {
            val off = TimeZone.getTimeZone(c.zoneId).rawOffset / 60_000
            var score = abs(off - raw)
            if (regionOf(c.zoneId) != country) score += 90
            if (c.zoneId.substringBefore('/') != region) score += 5
            if (score < bestScore) { bestScore = score; best = c }
        }
        return best
    }

    // ---- colour mixing -----------------------------------------------------------------------------------------

    /** One ramp, each colour stored as linear R, G, B and straight alpha. */
    private class Ramp(vararg row: Number) {
        val t: FloatArray
        private val lin: FloatArray

        init {
            val n = row.size / 7
            t = FloatArray(n) { row[it * 7].toFloat() }
            lin = FloatArray(n * 6 * 4)
            for (s in 0 until n) for (k in 0 until 6) {
                val c = row[s * 7 + 1 + k].toLong().toInt()
                val o = (s * 6 + k) * 4
                lin[o] = toLinear((c shr 16) and 0xff)
                lin[o + 1] = toLinear((c shr 8) and 0xff)
                lin[o + 2] = toLinear(c and 0xff)
                lin[o + 3] = ((c ushr 24) and 0xff) / 255f
            }
        }

        fun mix(stop: Int, token: Int, k: Float): Int {
            val a = (stop * 6 + token) * 4
            val b = a + 6 * 4
            fun at(i: Int) = lin[a + i] + (lin[b + i] - lin[a + i]) * k
            val alpha = (at(3) * 255f).roundToInt().coerceIn(0, 255)
            return (alpha shl 24) or (toSrgb(at(0)) shl 16) or (toSrgb(at(1)) shl 8) or toSrgb(at(2))
        }

        private fun toLinear(v: Int): Float {
            val c = v / 255.0
            return (if (c <= 0.04045) c / 12.92 else ((c + 0.055) / 1.055).pow(2.4)).toFloat()
        }

        private fun toSrgb(v: Float): Int {
            val x = v.toDouble()
            val s = if (x <= 0.0031308) x * 12.92 else 1.055 * x.pow(1 / 2.4) - 0.055
            return (s.coerceIn(0.0, 1.0) * 255).roundToInt()
        }
    }
}
