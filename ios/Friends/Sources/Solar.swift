import Foundation

enum Appearance: String, CaseIterable {
    case day = "Day", night = "Night", system = "System", sunset = "Sunset"
}

/// SZ Launcher's Sky.kt solar model. Resolve the nearest time-zone city locally without GPS or an online lookup.
struct Solar: Equatable {
    let night: Bool
    let top: UInt32
    let horizon: UInt32
    let accent: UInt32

    static func at(_ date: Date, city: City) -> Solar {
        let altitude = height(date, city)
        let evening = height(date.addingTimeInterval(600), city) < altitude
        let fraction = min(1, max(0, (6 - altitude) / 14))
        let t = fraction > 0.56 ? max(fraction, 0.561) : fraction
        let colors = evening ? dusk : dawn
        let index = colors.indices.dropFirst().first { colors[$0].0 >= t } ?? (colors.count - 1)
        let a = colors[index-1], b = colors[index]
        let weight = (t - a.0) / (b.0 - a.0)
        func mix(_ x: UInt32, _ y: UInt32) -> UInt32 {
            func linear(_ component: UInt32) -> Double {
                let s = Double(component & 255) / 255
                return s <= 0.04045 ? s / 12.92 : pow((s + 0.055) / 1.055, 2.4)
            }
            var value: UInt32 = 0
            for bit in [0, 8, 16] {
                let light = linear(x >> bit) * (1 - weight) + linear(y >> bit) * weight
                let s = light <= 0.0031308 ? light * 12.92 : 1.055 * pow(light, 1 / 2.4) - 0.055
                value |= UInt32((s * 255).rounded()) << bit
            }
            return value
        }
        return Solar(night: t > 0.56, top: mix(a.1, b.1), horizon: mix(a.2, b.2), accent: mix(a.3, b.3))
    }

    static func height(_ now: Date, _ city: City) -> Double {
        let rad = Double.pi / 180
        let d = now.timeIntervalSince1970 / 86400 - 0.5 + 2440588 - 2451545
        let m = rad * (357.5291 + 0.98560028 * d)
        let c = rad * (1.9148 * sin(m) + 0.02 * sin(2 * m) + 0.0003 * sin(3 * m))
        let l = m + c + rad * 102.9372 + Double.pi
        let dec = asin(sin(rad * 23.4397) * sin(l))
        let ra = atan2(sin(l) * cos(rad * 23.4397), cos(l))
        let h = rad * (280.16 + 360.9856235 * d + city.longitude) - ra
        let phi = rad * city.latitude
        return asin(sin(phi) * sin(dec) + cos(phi) * cos(dec) * cos(h)) / rad
    }

    private typealias Stop = (Double, UInt32, UInt32, UInt32)
    private static let dusk: [Stop] = [
        (0, 0xffffff, 0xffffff, 0x2c5cc5), (0.2, 0xfbf6f7, 0xffe3d1, 0x2c5cc5),
        (0.38, 0xe9e2fb, 0xffc7a3, 0x3847b8), (0.5, 0xc9bff4, 0xfbac80, 0x30309c),
        (0.56, 0xb1a6ec, 0xf59a72, 0x27237e), (0.561, 0x46479a, 0x874a63, 0xfbd8c4),
        (0.72, 0x262b6b, 0x4d386b, 0xd9c6f3), (0.87, 0x1b1f3e, 0x282845, 0xb0c3f5),
        (1, 0, 0, 0x9bbaf5)
    ]
    private static let dawn: [Stop] = [
        (0, 0xffffff, 0xffffff, 0x2c5cc5), (0.16, 0xf8f8fe, 0xfff0e9, 0x2c5cc5),
        (0.32, 0xe8e9fc, 0xffdcd0, 0x3549b8), (0.46, 0xcdcbf6, 0xfbbcbb, 0x2e339c),
        (0.56, 0xb3b0ee, 0xf3a2ae, 0x252880), (0.561, 0x3f4a9c, 0x7c4a72, 0xffd3d3),
        (0.72, 0x222e6a, 0x463a6c, 0xd3c9f5), (0.87, 0x1a2040, 0x252a48, 0xb0c3f5),
        (1, 0, 0, 0x9bbaf5)
    ]
}

struct City {
    let name: String
    let zone: String
    let latitude: Double
    let longitude: Double

    /// The one picked in Appearance, or the one of the iPhone’s time zone.
    static func chosen(_ name: String) -> City { places.first { $0.name == name } ?? resolve(.autoupdatingCurrent) }

    static func resolve(_ timeZone: TimeZone) -> City {
        if let exact = places.first(where: { $0.zone == timeZone.identifier }) { return exact }
        let region = timeZone.identifier.split(separator: "/").first
        let offset = timeZone.secondsFromGMT() - Int(timeZone.daylightSavingTimeOffset())
        func score(_ city: City) -> Int {
            guard let tz = TimeZone(identifier: city.zone) else { return .max }
            let delta = abs(tz.secondsFromGMT() - Int(tz.daylightSavingTimeOffset()) - offset)
            return delta + (city.zone.split(separator: "/").first == region ? 0 : 300)
        }
        return places.min { score($0) < score($1) } ?? places[0]
    }

    // Zone representatives from SZ Launcher sky/Sky.kt, preserving the launcher's first city for each zone.
    static let places: [City] = """
    Shenzhen|Asia/Shanghai|22.54|114.06
    Hong Kong|Asia/Hong_Kong|22.32|114.17
    Macau|Asia/Macau|22.20|113.55
    Taipei|Asia/Taipei|25.03|121.57
    Urumqi|Asia/Urumqi|43.83|87.62
    Tokyo|Asia/Tokyo|35.68|139.69
    Seoul|Asia/Seoul|37.57|126.98
    Pyongyang|Asia/Pyongyang|39.04|125.76
    Ulaanbaatar|Asia/Ulaanbaatar|47.89|106.91
    Singapore|Asia/Singapore|1.35|103.82
    Kuala Lumpur|Asia/Kuala_Lumpur|3.14|101.69
    Bangkok|Asia/Bangkok|13.76|100.50
    Ho Chi Minh City|Asia/Ho_Chi_Minh|10.82|106.63
    Phnom Penh|Asia/Phnom_Penh|11.56|104.92
    Vientiane|Asia/Vientiane|17.98|102.63
    Yangon|Asia/Yangon|16.87|96.20
    Jakarta|Asia/Jakarta|-6.21|106.85
    Bali|Asia/Makassar|-8.65|115.22
    Jayapura|Asia/Jayapura|-2.53|140.72
    Manila|Asia/Manila|14.60|120.98
    Brunei|Asia/Brunei|4.89|114.94
    Dili|Asia/Dili|-8.56|125.57
    Mumbai|Asia/Kolkata|19.08|72.88
    Karachi|Asia/Karachi|24.86|67.01
    Dhaka|Asia/Dhaka|23.81|90.41
    Kathmandu|Asia/Kathmandu|27.72|85.32
    Thimphu|Asia/Thimphu|27.47|89.64
    Colombo|Asia/Colombo|6.93|79.86
    Malé|Indian/Maldives|4.18|73.51
    Kabul|Asia/Kabul|34.56|69.21
    Tashkent|Asia/Tashkent|41.30|69.24
    Almaty|Asia/Almaty|43.24|76.89
    Bishkek|Asia/Bishkek|42.87|74.59
    Dushanbe|Asia/Dushanbe|38.56|68.79
    Ashgabat|Asia/Ashgabat|37.96|58.33
    Tehran|Asia/Tehran|35.69|51.39
    Dubai|Asia/Dubai|25.20|55.27
    Muscat|Asia/Muscat|23.59|58.41
    Doha|Asia/Qatar|25.29|51.53
    Manama|Asia/Bahrain|26.23|50.59
    Kuwait City|Asia/Kuwait|29.38|47.99
    Riyadh|Asia/Riyadh|24.71|46.68
    Baghdad|Asia/Baghdad|33.31|44.36
    Baku|Asia/Baku|40.41|49.87
    Tbilisi|Asia/Tbilisi|41.72|44.79
    Yerevan|Asia/Yerevan|40.18|44.51
    Amman|Asia/Amman|31.95|35.93
    Damascus|Asia/Damascus|33.51|36.29
    Beirut|Asia/Beirut|33.89|35.50
    Jerusalem|Asia/Jerusalem|31.77|35.21
    Sana'a|Asia/Aden|15.37|44.19
    Nicosia|Asia/Nicosia|35.19|33.38
    Istanbul|Europe/Istanbul|41.01|28.98
    Moscow|Europe/Moscow|55.76|37.62
    Yekaterinburg|Asia/Yekaterinburg|56.84|60.61
    Novosibirsk|Asia/Novosibirsk|55.01|82.93
    Krasnoyarsk|Asia/Krasnoyarsk|56.01|92.85
    Irkutsk|Asia/Irkutsk|52.29|104.28
    Vladivostok|Asia/Vladivostok|43.12|131.89
    Kaliningrad|Europe/Kaliningrad|54.71|20.51
    Minsk|Europe/Minsk|53.90|27.56
    Kyiv|Europe/Kiev|50.45|30.52
    Chisinau|Europe/Chisinau|47.01|28.86
    Bucharest|Europe/Bucharest|44.43|26.10
    Sofia|Europe/Sofia|42.70|23.32
    Athens|Europe/Athens|37.98|23.73
    Helsinki|Europe/Helsinki|60.17|24.94
    Tallinn|Europe/Tallinn|59.44|24.75
    Riga|Europe/Riga|56.95|24.11
    Vilnius|Europe/Vilnius|54.69|25.28
    Warsaw|Europe/Warsaw|52.23|21.01
    Prague|Europe/Prague|50.08|14.44
    Vienna|Europe/Vienna|48.21|16.37
    Budapest|Europe/Budapest|47.50|19.04
    Bratislava|Europe/Bratislava|48.15|17.11
    Belgrade|Europe/Belgrade|44.79|20.45
    Zagreb|Europe/Zagreb|45.81|15.98
    Berlin|Europe/Berlin|52.52|13.40
    Zurich|Europe/Zurich|47.38|8.54
    Rome|Europe/Rome|41.90|12.50
    Paris|Europe/Paris|48.86|2.35
    Brussels|Europe/Brussels|50.85|4.35
    Amsterdam|Europe/Amsterdam|52.37|4.90
    Luxembourg|Europe/Luxembourg|49.61|6.13
    Copenhagen|Europe/Copenhagen|55.68|12.57
    Oslo|Europe/Oslo|59.91|10.75
    Stockholm|Europe/Stockholm|59.33|18.07
    Madrid|Europe/Madrid|40.42|-3.70
    Valletta|Europe/Malta|35.90|14.51
    London|Europe/London|51.51|-0.13
    Lisbon|Europe/Lisbon|38.72|-9.14
    Dublin|Europe/Dublin|53.35|-6.26
    Reykjavik|Atlantic/Reykjavik|64.15|-21.94
    Azores|Atlantic/Azores|37.74|-25.67
    Canary Islands|Atlantic/Canary|28.12|-15.43
    Cape Verde|Atlantic/Cape_Verde|14.93|-23.51
    Cairo|Africa/Cairo|30.04|31.24
    Khartoum|Africa/Khartoum|15.50|32.56
    Tripoli|Africa/Tripoli|32.89|13.19
    Tunis|Africa/Tunis|36.81|10.18
    Algiers|Africa/Algiers|36.75|3.06
    Casablanca|Africa/Casablanca|33.57|-7.59
    Dakar|Africa/Dakar|14.72|-17.47
    Abidjan|Africa/Abidjan|5.36|-4.01
    Accra|Africa/Accra|5.60|-0.19
    Lagos|Africa/Lagos|6.52|3.38
    Kinshasa|Africa/Kinshasa|-4.44|15.27
    Luanda|Africa/Luanda|-8.84|13.23
    Addis Ababa|Africa/Addis_Ababa|9.03|38.74
    Nairobi|Africa/Nairobi|-1.29|36.82
    Dar es Salaam|Africa/Dar_es_Salaam|-6.79|39.21
    Kampala|Africa/Kampala|0.35|32.58
    Kigali|Africa/Kigali|-1.95|30.06
    Lusaka|Africa/Lusaka|-15.39|28.32
    Harare|Africa/Harare|-17.83|31.05
    Maputo|Africa/Maputo|-25.97|32.57
    Johannesburg|Africa/Johannesburg|-26.20|28.05
    Windhoek|Africa/Windhoek|-22.56|17.08
    Antananarivo|Indian/Antananarivo|-18.88|47.51
    Mauritius|Indian/Mauritius|-20.16|57.50
    Réunion|Indian/Reunion|-20.88|55.45
    New York|America/New_York|40.71|-74.01
    Detroit|America/Detroit|42.33|-83.05
    Toronto|America/Toronto|43.65|-79.38
    Chicago|America/Chicago|41.88|-87.63
    Winnipeg|America/Winnipeg|49.90|-97.14
    Mexico City|America/Mexico_City|19.43|-99.13
    Monterrey|America/Monterrey|25.69|-100.32
    Denver|America/Denver|39.74|-104.99
    Phoenix|America/Phoenix|33.45|-112.07
    Calgary|America/Edmonton|51.05|-114.07
    Los Angeles|America/Los_Angeles|34.05|-118.24
    Vancouver|America/Vancouver|49.28|-123.12
    Tijuana|America/Tijuana|32.51|-117.04
    Anchorage|America/Anchorage|61.22|-149.90
    Honolulu|Pacific/Honolulu|21.31|-157.86
    Halifax|America/Halifax|44.65|-63.58
    St. John's|America/St_Johns|47.56|-52.71
    Nuuk|America/Godthab|64.18|-51.69
    Havana|America/Havana|23.11|-82.37
    Kingston|America/Jamaica|18.02|-76.80
    Santo Domingo|America/Santo_Domingo|18.49|-69.93
    San Juan|America/Puerto_Rico|18.47|-66.11
    Port-au-Prince|America/Port-au-Prince|18.59|-72.31
    Guatemala City|America/Guatemala|14.63|-90.51
    San Salvador|America/El_Salvador|13.69|-89.22
    Tegucigalpa|America/Tegucigalpa|14.07|-87.19
    Managua|America/Managua|12.11|-86.24
    San José|America/Costa_Rica|9.93|-84.08
    Panama City|America/Panama|8.98|-79.52
    Bogotá|America/Bogota|4.71|-74.07
    Caracas|America/Caracas|10.48|-66.90
    Quito|America/Guayaquil|-0.18|-78.47
    Lima|America/Lima|-12.05|-77.04
    La Paz|America/La_Paz|-16.49|-68.12
    Santiago|America/Santiago|-33.45|-70.67
    Buenos Aires|America/Argentina/Buenos_Aires|-34.60|-58.38
    Montevideo|America/Montevideo|-34.90|-56.16
    Asunción|America/Asuncion|-25.26|-57.58
    São Paulo|America/Sao_Paulo|-23.55|-46.63
    Manaus|America/Manaus|-3.12|-60.02
    Recife|America/Recife|-8.05|-34.88
    Sydney|Australia/Sydney|-33.87|151.21
    Melbourne|Australia/Melbourne|-37.81|144.96
    Brisbane|Australia/Brisbane|-27.47|153.03
    Adelaide|Australia/Adelaide|-34.93|138.60
    Darwin|Australia/Darwin|-12.46|130.84
    Perth|Australia/Perth|-31.95|115.86
    Hobart|Australia/Hobart|-42.88|147.33
    Auckland|Pacific/Auckland|-36.85|174.76
    Port Moresby|Pacific/Port_Moresby|-9.44|147.18
    Nouméa|Pacific/Noumea|-22.28|166.46
    Suva|Pacific/Fiji|-18.14|178.44
    Apia|Pacific/Apia|-13.83|-171.76
    Nuku'alofa|Pacific/Tongatapu|-21.14|-175.20
    Tahiti|Pacific/Tahiti|-17.54|-149.57
    Guam|Pacific/Guam|13.44|144.79
    Kiritimati|Pacific/Kiritimati|1.87|-157.43
    """.split(separator: "\n").compactMap { line in
        let fields = line.split(separator: "|")
        guard fields.count == 4, let lat = Double(fields[2]), let lon = Double(fields[3]) else { return nil }
        return City(name: String(fields[0]), zone: String(fields[1]), latitude: lat, longitude: lon)
    }
}
