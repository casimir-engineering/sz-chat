import SwiftUI

/// The pages with settings, by the names and signs they have in the app.
enum SettingsPlace: Hashable {
    case settings, profile, devices, folders, apps, assistant, appearance, background, updates, translation, notifications, privacy, storage,
         arriving, relays, licenses, agents, reading, assistantSettings

    /// It opens over Settings, as it does over the assistant's chat.
    var isSheet: Bool { self == .agents || self == .reading || self == .assistantSettings }

    var sign: String {
        switch self {
        case .settings: "gearshape"
        case .profile: "person.crop.circle"
        case .devices: "iphone.and.arrow.forward"
        case .folders: "folder"
        case .apps: "square.grid.2x2"
        case .assistant, .agents, .reading, .assistantSettings: "sparkles"
        case .appearance, .background: "paintpalette.fill"
        case .updates: "arrow.down.circle"
        case .translation: "character.bubble"
        case .notifications: "bell.badge"
        case .privacy: "eye"
        case .storage, .arriving: "internaldrive"
        case .relays: "antenna.radiowaves.left.and.right"
        case .licenses: "doc.text"
        }
    }
}

/// What the search of the settings can find. `row` is the title of the row on the page, or nil for the page itself.
struct SettingsEntry: Identifiable {
    let place: SettingsPlace
    let row: String?
    let title: String
    let path: [String]
    private let inTitle: [String]
    private let others: [String]
    var id: String { "\(place) \(row == nil) \(title) \(path.joined())" }

    init(_ place: SettingsPlace, row: String?, title: String, path: [String], words: String) {
        self.place = place
        self.row = row
        self.title = title
        self.path = path
        inTitle = Self.parts(title)
        others = Self.parts(words)
    }

    private static func pieces(_ text: String) -> [String] {
        PickMatch.fold(text).split { $0.isWhitespace || $0 == "/" }.map(String.init)
    }
    private static func bare(_ word: String) -> String { word.filter { $0.isLetter || $0.isNumber } }

    /// "Wi-Fi" is found as wifi, wi and fi.
    private static func parts(_ text: String) -> [String] {
        pieces(text).flatMap { $0.split { !$0.isLetter && !$0.isNumber }.map(String.init) + [bare($0)] }.filter { !$0.isEmpty }
    }

    static func typed(_ words: String) -> [String] { pieces(words).map(bare).filter { !$0.isEmpty } }

    /// Those where each word begins a word of the title and, after them, those with one of the other words, the likeliest first.
    static func find(_ words: String, in table: [SettingsEntry]) -> [SettingsEntry] {
        let wanted = typed(words)
        guard !wanted.isEmpty else { return [] }
        var named = [SettingsEntry](), rest = [(one:SettingsEntry,far:Int)]()
        for one in table {
            var far = 0, fits = true, all = true
            for word in wanted where !one.inTitle.contains(where:{ $0.hasPrefix(word) }) {
                all = false
                guard let at = one.others.firstIndex(where:{ $0.hasPrefix(word) }) else { fits = false; break }
                far += at
            }
            if fits { if all { named.append(one) } else { rest.append((one,far)) } }
        }
        return named + rest.enumerated().sorted { ($0.element.far,$0.offset) < ($1.element.far,$1.offset) }.map(\.element.one)
    }
}

/// Every setting that is on this device now, in the order of the pages. A new setting gets one line here: the title its row has on the
/// page, other words people may look for, the likeliest first, and when it is there. The row itself needs `findable` with the same title.
@MainActor func settingsTable(_ core: Friends, session: AssistantSession, storage: StorageUse, translation: Translation, updates: AppUpdates,
                              permissions: Permissions, mode: Appearance, photo: Bool) -> [SettingsEntry] {
    var all = [SettingsEntry]()
    func page(_ place: SettingsPlace, _ title: String?, _ words: String, in path: [String] = [], when here: Bool = true) {
        if here, let title, !title.isEmpty { all.append(SettingsEntry(place,row:nil,title:title,path:path,words:words)) }
    }
    func row(_ place: SettingsPlace, _ path: [String], _ title: String?, _ words: String, when here: Bool = true) {
        if here, let title, !title.isEmpty { all.append(SettingsEntry(place,row:title,title:title,path:path,words:words)) }
    }
    let settings = core.settings, profile = core.profile
    let device = UIDevice.current.model

    let me = ["Profile"], known = !profile.object("id").text("friends_id").isEmpty
    let friend = profile.object("links").object("friend"), invites = !friend.text("url").isEmpty
    page(.profile,"Profile","account me name picture photo avatar")
    row(.profile,me,"Change picture","photo avatar image camera profile",when:known)
    row(.profile,me,"Show QR code","scan id share add friend")
    row(.profile,me,profile.object("name").text("value").isEmpty ? "Set name" : "Edit name","rename nickname display profile change",when:known)
    row(.profile,me,"Friends ID","username account number share add",when:!core.ownID.isEmpty)
    row(.profile,me,"Copy invite link","share add friend url",when:invites)
    row(.profile,me,"Share invite link","send add friend url",when:invites)
    row(.profile,me,"Reset link","invite new url revoke stop",when:invites && friend.object("reset").text("action") == "reset_friend_link")

    let devices = ["Devices"]
    page(.devices,"Devices","computer tablet phone desktop ipad mac sync backup transfer move new sessions")
    row(.devices,devices,"Link requests","approve allow new device",when:!core.list.rows("join_requests").isEmpty)
    row(.devices,devices,"Your devices","rename remove unlink computer tablet name",when:!profile.object("devices").rows("rows").isEmpty)
    row(.devices,devices,profile.object("devices").object("files").text("label"),"copy photos sync transfer")
    row(.devices,devices,"Link a device","add new another computer tablet phone sync backup transfer move restore")
    row(.devices,devices,"My QR code","scan id share add friend",when:!core.ownID.isEmpty)

    page(.folders,"Chat folders","tabs groups sort order organize",when:core.supportsFolders)
    row(.folders,["Chat folders"],"New folder","create add make tab",when:core.supportsFolders && core.folderBook != nil)
    page(.apps,"Linked apps","connect unlink accounts older messages history import bots",when:core.supportsPlugins)
    if core.supportsPlugins {
        row(.apps,["Linked apps"],"Translate all chats","language automatic every",when:core.apps.contains { AppTranslation.shows($0,translation.state) })
        row(.apps,["Linked apps"],"Bring older messages","history import past earlier",when:core.apps.contains(where:core.bringsOlder))
    }

    page(.assistant,"Assistant chat","ai agent bot ask help",when:core.supportsFolders)
    // Its menu is closed while it works.
    if core.supportsFolders, let agent = session.active, !session.busy, !session.saving {
        let menu = ["Assistant chat"], own = menu + ["Assistant settings"]
        page(.agents,"Manage agents","ai assistant choose change switch new bot",in:menu)
        page(.reading,"What it can read","ai assistant permissions chats access privacy allow",in:menu,when:AgentRights(core,agent.id).can(.read))
        page(.assistantSettings,"Assistant settings","ai agent bot options",in:menu)
        row(.assistantSettings,own,"Model","ai choose change engine")
        row(.assistantSettings,own,"OpenRouter key","ai api password credit")
        row(.assistantSettings,own,"What it can do","ai permissions abilities allow rights")
        for ability in AgentAbility.allCases { row(.assistantSettings,own + ["What it can do"],"\(ability.title)","ai assistant permissions allow") }
        row(.assistant,menu,"Clear chat","ai assistant delete history erase new")
    }

    let look = ["Appearance"], back = look + ["Chat background"]
    page(.appearance,"Appearance","theme look design style colors colours dark light mode font")
    for option in Appearance.allCases {
        let words = switch option {
        case .day: "light white bright theme mode"
        case .night: "dark black theme mode"
        case .system: "automatic theme dark light default mode"
        case .sunset: "sunrise sun evening automatic theme dark"
        }
        row(.appearance,look,option.rawValue,words)
    }
    row(.appearance,look,"Follow the sun in","city sunset sunrise place location",when:mode == .sunset)
    row(.appearance,look,"Message text size","font letters bigger larger smaller zoom")
    row(.appearance,look,"Message corners","round bubbles shape radius")
    page(.background,"Chat background","wallpaper picture photo image colors colours",in:look)
    row(.background,back,photo ? "Choose another photo" : "Choose a photo","wallpaper picture image gallery")
    row(.background,back,"Blur the photo","wallpaper picture unsharp soft",when:photo)
    row(.background,back,"Colors","colours wallpaper tone")
    row(.background,back,"Wallpaper pattern","background drawings doodles",when:!photo)

    page(.updates,"App updates","version build new upgrade install about")
    row(.updates,["App updates"],"Update now","version new install upgrade",when:updates.offersInstall)
    row(.updates,["App updates"],"Check for updates","version new upgrade",when:updates.offersCheck)
    row(.updates,["App updates"],"What’s new","changes changed notes version history repaired fixed calls",when:!WhatsNew.versions.isEmpty)

    if core.supportsTranslation {
        let path = ["Translation"], state = translation.state, on = state.flag("on"), router = state.text("engine") == "openrouter"
        page(.translation,"Translation","language translate foreign english chinese")
        if !state.isEmpty {
            let to = state.text("to").nonempty ?? Translation.own(state["languages"] as? [String] ?? [])
            row(.translation,path,core.translatesSingle ? "Translate chats" : "Translate messages","language foreign automatic")
            row(.translation,path,"Translate all chats","language automatic every",when:on && core.translatesSingle)
            row(.translation,path,"My language","translate into english chinese",when:on)
            row(.translation,path,"Never translate","language skip exceptions",when:on)
            row(.translation,path,"Only translate messages with Chinese characters","language",when:on && translation.writes && !to.hasPrefix("zh"))
            row(.translation,path,"Translate button when writing","language send reply",when:on && translation.writes)
            row(.translation,path,"Translated by","service provider server engine openrouter free",when:on)
            row(.translation,path,"Model","ai translate engine",when:on && router)
            row(.translation,path,"OpenRouter key","api password credit",when:on && router)
            if #available(iOS 26, *) { row(.translation,path,"Languages on this device","download offline translate") }
        }
    }

    let alerts = ["Notifications and sounds"]
    page(.notifications,"Notifications and sounds","alerts ring ringtone tone vibrate mute silent push message")
    row(.notifications,alerts,"Message notifications","alerts on off push mute silent",when:!settings.object("notifications").isEmpty)
    row(.notifications,alerts,"Allow notifications","permission alerts push",when:settings.object("notifications").object("action").text("action") == "allow_notifications")
    row(.notifications,alerts,"Turn on notifications","permission alerts push off",when:permissions.off(core))
    row(.notifications,alerts,"Sound","tone mute silent quiet noise")
    row(.notifications,alerts,"Ring while locked","calls ringtone incoming lock screen phone")

    let privacy = settings.object("privacy"), seen = privacy.text("label")
    page(.privacy,seen,"privacy private hide online status visible")
    if !seen.isEmpty {
        for (kind,words) in [("read","receipts seen ticks blue"),("typing","writing recording status"),("last_seen","online status active time")] {
            row(.privacy,[seen],privacy.object(kind).text("label"),words + " hide privacy")
        }
    }

    let store = ["Data and storage"], sizes = settings.object("auto_files"), arriving = sizes.text("label")
    page(.storage,"Data and storage","space memory disk full files photos network usage wifi mobile cellular")
    page(.arriving,arriving,"automatic download media videos auto",in:store)
    if !arriving.isEmpty {
        row(.arriving,store + [arriving],sizes.object("mobile").text("label"),"cellular automatic download photos videos roaming lte 4g 5g")
        row(.arriving,store + [arriving],sizes.object("wifi").text("label"),"wlan automatic download photos videos")
    }
    row(.storage,store,"On this \(device)","storage space memory used size full",when:!storage.data.isEmpty)
    row(.storage,store,"Delete photos and files…","clear free space cache storage clean remove",when:storage.chats.count > 1)
    row(.storage,store,"Photos and files by chat","storage space clear delete size media",when:!storage.chats.isEmpty)
    row(.storage,store,"Delete history","clear erase remove chats messages conversations",when:!settings.object("history").object("confirm").isEmpty)

    let mesh = settings.object("mesh"), relays = ["Bluetooth relays"]
    if core.supportsMesh, !mesh.isEmpty {
        page(.relays,"Bluetooth relays","mesh nearby pass on share hops")
        row(.relays,relays,"SZ Chat","relay mesh pass on friends")
        row(.relays,relays,"BitChat","relay mesh bluetooth pass on")
        row(.relays,relays,"Maximum hops","relay mesh distance limit")
        row(.relays,relays,"SZ Chat pictures","relay mesh photo size limit")
        row(.relays,relays,"Data per hour","relay mesh size limit")
        row(.settings,[],"Debug mode","developer privacy note message info",when:mesh["debug"] != nil)
    }
    row(.settings,[],"Download links","share file url revoke",when:!profile.object("links").rows("downloads").isEmpty)
    row(.settings,[],"Feedback button","edge hide report bug",when:core.supportsFeedback)
    row(.settings,[],"Send feedback","help support contact problem bug report idea question",when:core.supportsFeedback)
    row(.settings,[],"Call log","calls problem sound voice report",when:core.supportsFeedback)
    page(.licenses,"Licenses","legal copyright about open source code")
    return all
}
