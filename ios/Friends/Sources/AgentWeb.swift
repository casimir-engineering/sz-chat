import UIKit

// The web, and pictures for folders, groups and the person.
extension AgentHands {
    func prepareWeb(_ tool: String, _ given: Given) async throws -> Prepared {
        func text(_ name: String) -> String { given[name] as? String ?? "" }
        switch tool {
        case "web_search": return Prepared { Outcome(told:try await self.webSearch(text("words"))) }
        case "web_page": return Prepared { Outcome(told:try await self.webPage(text("address"))) }
        case "folder_picture":
            let folder = try folder(text("folder"))
            return Prepared { try await self.folderPicture(folder,given) }
        case "group_picture":
            let chat = try chat(given)
            try await changeable(chat)
            let next = try await picture(given), name = title(chat)
            return Prepared(title:"Change the picture of “\(name)”?",detail:"Everybody in the group sees the new picture." + next.origin,button:"Change",photo:next.photo) {
                _ = try await self.core.ask("change_group",["group_id":GroupChat.rawID(chat) ?? "","picture":Friends.choice(next.photo)])
                return self.pictured("New picture for the group “\(name)”",next)
            }
        case "my_picture":
            let next = try await picture(given)
            return Prepared(title:"Change your picture?",detail:"Your friends see it." + next.origin,button:"Change",photo:next.photo) {
                _ = try await self.core.ask("set_picture",["picture":Friends.choice(next.photo)])
                return self.pictured("You have a new picture",next)
            }
        default: throw ToolFailure("There is no tool \(tool) here.")
        }
    }

    /// The folder or group whose picture is to change is there.
    func pictured(_ tool: String, _ given: Given) async throws {
        if tool == "folder_picture" { _ = try folder(given["folder"] as? String ?? "") }
        if tool == "group_picture" { try await changeable(chat(given)) }
    }
    private func changeable(_ chat: String) async throws {
        guard changeable(try await group(chat)).contains("picture") else { throw ToolFailure("The person can’t change the picture of this group.") }
    }

    // The web

    private func webSearch(_ words: String) async throws -> JSON {
        let hits = try await WebFetch.search(words)
        addresses = hits.map(\.url)
        return ["results":hits.map { ["title":$0.title,"address":$0.url,"text":$0.text] as JSON }]
    }

    private func webPage(_ address: String) async throws -> JSON {
        let page = try await WebFetch.open(address)
        addresses = page.links.map(\.url) + page.pictures.map(\.url) + [page.url]
        return ["address":page.url,"title":page.title,"text":String(page.text.prefix(14_000)),
                "links":page.links.prefix(60).map { ["label":$0.label,"address":$0.url] as JSON },
                "pictures":page.pictures.prefix(25).map { picture -> JSON in
                    var told: JSON = ["address":picture.url,"kind":picture.kind]
                    if !picture.label.isEmpty { told["label"] = picture.label }
                    if picture.width > 0 { told["width"] = picture.width }
                    return told
                }]
    }

    // Pictures

    /// `site`: the website it comes from. `cost`: what it took to generate it.
    private struct Next {
        let photo: ProfilePhoto
        var site = "", cost = ""
        var origin: String { site.isEmpty ? "" : "\n\nFrom \(site)" }
    }

    private func pictured(_ line: String, _ next: Next, undo: (() async throws -> Void)? = nil) -> Outcome {
        var told: JSON = ["done":true,"note":"The person sees the new picture above your answer."]
        if !next.site.isEmpty { told["picture_from"] = next.site }
        return Outcome(told:told,photo:next.photo,line:line + (next.site.isEmpty ? "" : ", from \(next.site)") + (next.cost.isEmpty ? "" : " · \(next.cost)"),undo:undo)
    }

    private func logo(_ website: String) async throws -> Next {
        do {
            let found = try await SiteLogo.find(website)
            return Next(photo:found.photo,site:found.site)
        } catch let failure as WebFetch.Failure {
            let host = WebFetch.host(WebFetch.address(website) ?? "")
            let other = host == "x.com" || host.hasSuffix(".x.com") || host.hasSuffix("twitter.com")
            throw ToolFailure(failure.text + (other ? " Now call this tool again with website set to the company’s own website. If you don’t know it, use search instead."
                : " Now call this tool again with search set to the name and the word logo.") + " In your answer, say in a few words where the picture is from.")
        }
    }

    /// Models fill in more than they need now and then. What the person most likely meant goes first, what costs money last.
    private func picture(_ given: Given) async throws -> Next {
        func text(_ name: String) -> String? { (given[name] as? String)?.nonempty }
        if let website = text("website") { return try await logo(website) }
        if let address = text("address") {
            do {
                guard let photo = SiteLogo.whole(try await WebFetch.image(address)) else { throw WebFetch.Failure("This isn’t a picture that can be used.") }
                return Next(photo:photo,site:WebFetch.host(WebFetch.address(address) ?? ""))
            } catch let failure as WebFetch.Failure {
                // The address of a page was given instead.
                do { return try await logo(address) } catch is ToolFailure { throw failure }
            }
        }
        if let words = text("search") {
            let found = try await SiteLogo.searched(words)
            return Next(photo:found.photo,site:found.site)
        }
        if let icon = text("icon") {
            guard let drawing = PictureIcon.all.first(where:{ $0.id.caseInsensitiveCompare(icon) == .orderedSame }) else {
                throw ToolFailure("There is no icon \(icon). There are: \(PictureIcon.all.map(\.id).joined(separator:", ")).")
            }
            guard let photo = drawing.photo(on:IconColor.all.first { $0.id == text("color") } ?? IconColor.all[0]) else { throw ToolFailure("This icon can’t be used.") }
            return Next(photo:photo)
        }
        guard let wanted = text("describe") else { throw ToolFailure("Say where the picture comes from: website, search, address, icon or describe.") }
        made += 1
        if made > 3 { throw ToolFailure("Three pictures were made for this request already. Ask the person before making more.") }
        let models = PictureModels.all
        await models.load()
        let result = try await models.make(wanted,model:models.chosen(UserDefaults.standard.string(forKey:"pictureModel") ?? ""),key:Translation.shared.key)
        return Next(photo:result.photo,cost:result.cost)
    }

    private func set(_ picture: JSON, _ folder: ChatFolder) async throws {
        _ = try await core.ask("set_folder_picture",["folder_id":folder.id,"picture":picture])
        core.refreshFolders()
    }

    private func folderPicture(_ folder: ChatFolder, _ given: Given) async throws -> Outcome {
        guard core.sharesFolders else { throw ToolFailure("Folders can’t have pictures here yet.") }
        // The picture it has now, to put it back.
        let before: JSON = folder.picture.isEmpty ? ["kind":"none"]
            : ["kind":"image","data_base64":((try? Data(contentsOf:URL(fileURLWithPath:folder.picture))) ?? Data()).base64EncodedString()]
        let back: (() async throws -> Void)? = before.text("kind") == "image" && before.text("data_base64").isEmpty ? nil : { try await self.set(before,folder) }
        if given["remove"] as? Bool == true {
            if folder.picture.isEmpty { throw ToolFailure("This folder has no picture.") }
            try await set(["kind":"none"],folder)
            return Outcome(line:"Removed the picture of “\(folder.name)”",undo:back)
        }
        let next = try await picture(given)
        try await set(Friends.choice(next.photo),folder)
        return pictured("New picture for “\(folder.name)”",next,undo:back)
    }
}
