import Foundation

/// Every emoji, in the groups and the order of the Android app (from Telegram's EmojiData).
struct EmojiList: Identifiable {
    let name: String
    let icon: String
    let emoji: [String]
    var id: String { name }

    static let groups: [EmojiList] = [
        EmojiList("Smileys and people","face.smiling","""
            😀 😃 😄 😁 😆 🥹 😅 😂 🤣 🥲 ☺ 😊 😇 🙂 🙃 😉 😌 😍 🥰 😘 😗 😙 😚 😋 😛 😝 😜 🤪 🤨 🧐 🤓 😎 🥸 🤩 🥳 🙂‍↕ 😏 😒 🙂‍↔ 😞 😔 😟 😕 🙁 ☹ 😣 😖 😫 😩 🥺 😢 😭 😤 😠 😡 🤬 🤯 😳 🥵 🥶 😶‍🌫 😱 😨 😰 😥 😓 🤗 🤔 🫣 🤭 🫢 🫡 \
            🤫 🫠 🤥 😶 🫥 😐 🫤 😑 🫨 😬 🙄 😯 😦 😧 😮 😲 🥱 🫩 🫪 😴 🤤 😪 😮‍💨 😵 😵‍💫 🤐 🥴 🤢 🤮 🤧 😷 🤒 🤕 🤑 🤠 😈 👿 👹 👺 🤡 💩 👻 💀 ☠ 👽 👾 🤖 🎃 😺 😸 😹 😻 😼 😽 🙀 😿 😾 🫶 🤲 👐 🙌 👏 🤝 👍 👎 👊 ✊ 🤛 🤜 🫷 🫸 🤞 ✌ \
            🫰 🤟 🤘 👌 🤌 🤏 🫳 🫴 👈 👉 👆 👇 ☝ ✋ 🤚 🖐 🖖 👋 🤙 🫲 🫱 💪 🦾 🖕 ✍ 🙏 🫵 🦶 🦵 🦿 💄 💋 👄 🫦 🦷 👅 👂 🦻 👃 🫆 👣 👁 👀 🫀 🫁 🧠 🗣 👤 👥 🫂 👶 👧 🧒 👦 👩 🧑 👨 👩‍🦱 🧑‍🦱 👨‍🦱 👩‍🦰 🧑‍🦰 👨‍🦰 👱‍♀ 👱 👱‍♂ \
            👩‍🦳 🧑‍🦳 👨‍🦳 👩‍🦲 🧑‍🦲 👨‍🦲 🧔‍♀ 🧔 🧔‍♂ 👵 🧓 👴 👲 👳‍♀ 👳 👳‍♂ 🧕 👮‍♀ 👮 👮‍♂ 👷‍♀ 👷 👷‍♂ 💂‍♀ 💂 💂‍♂ 🕵‍♀ 🕵 🕵‍♂ 👩‍⚕ 🧑‍⚕ 👨‍⚕ 👩‍🌾 🧑‍🌾 👨‍🌾 👩‍🍳 🧑‍🍳 👨‍🍳 👩‍🎓 🧑‍🎓 👨‍🎓 👩‍🎤 🧑‍🎤 \
            👨‍🎤 👩‍🏫 🧑‍🏫 👨‍🏫 👩‍🏭 🧑‍🏭 👨‍🏭 👩‍💻 🧑‍💻 👨‍💻 👩‍💼 🧑‍💼 👨‍💼 👩‍🔧 🧑‍🔧 👨‍🔧 👩‍🔬 🧑‍🔬 👨‍🔬 👩‍🎨 🧑‍🎨 👨‍🎨 👩‍🚒 🧑‍🚒 👨‍🚒 👩‍✈ 🧑‍✈ 👨‍✈ 👩‍🚀 🧑‍🚀 👨‍🚀 👩‍⚖ 🧑‍⚖ 👨‍⚖ 👰‍♀ 👰 👰‍♂ 🤵‍♀ \
            🤵 🤵‍♂ 👸 🫅 🤴 🥷 🦸‍♀ 🦸 🦸‍♂ 🦹‍♀ 🦹 🦹‍♂ 🤶 🧑‍🎄 🎅 🧙‍♀ 🧙 🧙‍♂ 🧝‍♀ 🧝 🧝‍♂ 🧌 🧛‍♀ 🧛 🧛‍♂ 🧟‍♀ 🧟 🧟‍♂ 🧞‍♀ 🧞 🧞‍♂ 🧜‍♀ 🧜 🧜‍♂ 🧚‍♀ 🧚 🧚‍♂ 👼 🤰 🫄 🫃 🤱 👩‍🍼 🧑‍🍼 👨‍🍼 🙇‍♀ 🙇 🙇‍♂ 💁‍♀ \
            💁 💁‍♂ 🙅‍♀ 🙅 🙅‍♂ 🙆‍♀ 🙆 🙆‍♂ 🙋‍♀ 🙋 🙋‍♂ 🧏‍♀ 🧏 🧏‍♂ 🤦‍♀ 🤦 🤦‍♂ 🤷‍♀ 🤷 🤷‍♂ 🙎‍♀ 🙎 🙎‍♂ 🙍‍♀ 🙍 🙍‍♂ 💇‍♀ 💇 💇‍♂ 💆‍♀ 💆 💆‍♂ 🧖‍♀ 🧖 🧖‍♂ 💅 🤳 💃 🕺 🧑‍🩰 👯‍♀ 👯 👯‍♂ 🕴 👩‍🦽 🧑‍🦽 \
            👨‍🦽 👩‍🦽‍➡ 🧑‍🦽‍➡ 👨‍🦽‍➡ 👩‍🦼 🧑‍🦼 👨‍🦼 👩‍🦼‍➡ 🧑‍🦼‍➡ 👨‍🦼‍➡ 🚶‍♀ 🚶 🚶‍♂ 🚶‍♀‍➡ 🚶‍➡ 🚶‍♂‍➡ 👩‍🦯 🧑‍🦯 👨‍🦯 👩‍🦯‍➡ 🧑‍🦯‍➡ 👨‍🦯‍➡ 🧎‍♀ 🧎 🧎‍♂ 🏃‍♀ 🏃 🏃‍♂ 🏃‍♀‍➡ 🏃‍➡ 🏃‍♂‍➡ 🧎‍♀‍➡ \
            🧎‍➡ 🧎‍♂‍➡ 🧍‍♀ 🧍 🧍‍♂ 👫 👭 👬 👩‍❤‍👨 👩‍❤‍👩 💑 👨‍❤‍👨 👩‍❤‍💋‍👨 👩‍❤‍💋‍👩 💏 👨‍❤‍💋‍👨 🪢 🧶 🧵 🪡 🧥 🥼 🦺 👚 👕 👖 🩲 🩳 👔 👗 👙 🩱 👘 🥻 🩴 🥿 👠 👡 👢 👞 👟 🥾 🧦 🧤 🧣 🎩 🧢 👒 🎓 ⛑ 🪖 👑 💍 👝 👛 \
            👜 💼 🎒 🧳 👓 🕶 🥽 🌂
            """),
        EmojiList("Animals and nature","pawprint","""
            🐶 🐱 🐭 🐹 🐰 🦊 🐻 🐼 🐻‍❄ 🐨 🐯 🦁 🐮 🐷 🐽 🐸 🐵 🙈 🙉 🙊 🐒 🐔 🐧 🐦 🐤 🐣 🐥 🪿 🦆 🐦‍⬛ 🦅 🦉 🦇 🐺 🐗 🐴 🦄 🫎 🐝 🪱 🐛 🦋 🐌 🐞 🐜 🪰 🪲 🪳 🦟 🦗 🕷 🕸 🦂 🐢 🐍 🦎 🦖 🦕 🐙 🦑 🪼 🦐 🦞 🦀 🐡 🐠 🐟 🐬 🐳 🐋 🫍 🦈 🦭 \
            🐊 🐅 🐆 🦓 🦍 🦧 🫈 🦣 🐘 🦛 🦏 🐪 🐫 🦒 🦘 🦬 🐃 🐂 🐄 🫏 🐎 🐖 🐏 🐑 🦙 🐐 🦌 🐕 🐩 🦮 🐕‍🦺 🐈 🐈‍⬛ 🪶 🪽 🐓 🦃 🦤 🦚 🦜 🦢 🦩 🕊 🐇 🦝 🦨 🦡 🦫 🦦 🦥 🐁 🐀 🐿 🦔 🐾 🐉 🐲 🐦‍🔥 🌵 🎄 🌲 🌳 🌴 🪾 🪵 🌱 🌿 ☘ 🍀 🎍 🪴 🎋 \
            🍃 🍂 🍁 🪺 🪹 🍄 🍄‍🟫 🐚 🪸 🪨 🛘 🌾 💐 🌷 🌹 🥀 🪻 🪷 🌺 🌸 🌼 🌻 🌞 🌝 🌛 🌜 🌚 🌕 🌖 🌗 🌘 🌑 🌒 🌓 🌔 🌙 🌎 🌍 🌏 🪐 💫 ⭐ 🌟 ✨ ⚡ ☄ 💥 🔥 🫯 🌪 🌈 ☀ 🌤 ⛅ 🌥 ☁ 🌦 🌧 ⛈ 🌩 🌨 ❄ ☃ ⛄ 🌬 💨 💧 💦 🫧 ☔ ☂ 🌊 🌫
            """),
        EmojiList("Food and drink","fork.knife","""
            🍏 🍎 🍐 🍊 🍋 🍋‍🟩 🍌 🍉 🍇 🍓 🫐 🍈 🍒 🍑 🥭 🍍 🥥 🥝 🍅 🍆 🥑 🫛 🥦 🥬 🥒 🌶 🫑 🌽 🥕 🫒 🧄 🧅 🥔 🫜 🍠 🫚 🥐 🥯 🍞 🥖 🥨 🧀 🥚 🍳 🧈 🥞 🧇 🥓 🥩 🍗 🍖 🦴 🌭 🍔 🍟 🍕 🫓 🥪 🥙 🧆 🌮 🌯 🫔 🥗 🥘 🫕 🥫 🫙 🍝 🍜 🍲 🍛 🍣 🍱 \
            🥟 🦪 🍤 🍙 🍚 🍘 🍥 🥠 🥮 🍢 🍡 🍧 🍨 🍦 🥧 🧁 🍰 🎂 🍮 🍭 🍬 🍫 🍿 🍩 🍪 🌰 🥜 🫘 🍯 🥛 🫗 🍼 🫖 ☕ 🍵 🧃 🥤 🧋 🍶 🍺 🍻 🥂 🍷 🥃 🍸 🍹 🧉 🍾 🧊 🥄 🍴 🍽 🥣 🥡 🥢 🧂
            """),
        EmojiList("Activities","soccerball","""
            ⚽ 🏀 🏈 ⚾ 🥎 🎾 🏐 🏉 🥏 🎱 🪀 🏓 🏸 🏒 🏑 🥍 🏏 🪃 🥅 ⛳ 🪁 🛝 🏹 🎣 🤿 🥊 🥋 🎽 🛹 🛼 🛷 ⛸ 🥌 🎿 ⛷ 🏂 🪂 🏋‍♀ 🏋 🏋‍♂ 🤼‍♀ 🤼 🤼‍♂ 🤸‍♀ 🤸 🤸‍♂ ⛹‍♀ ⛹ ⛹‍♂ 🤺 🤾‍♀ 🤾 🤾‍♂ 🏌‍♀ 🏌 🏌‍♂ 🏇 🧘‍♀ 🧘 🧘‍♂ \
            🏄‍♀ 🏄 🏄‍♂ 🏊‍♀ 🏊 🏊‍♂ 🤽‍♀ 🤽 🤽‍♂ 🚣‍♀ 🚣 🚣‍♂ 🧗‍♀ 🧗 🧗‍♂ 🚵‍♀ 🚵 🚵‍♂ 🚴‍♀ 🚴 🚴‍♂ 🏆 🥇 🥈 🥉 🏅 🎖 🏵 🎗 🎫 🎟 🎪 🤹‍♀ 🤹 🤹‍♂ 🎭 🩰 🎨 🫟 🎬 🎤 🎧 🎼 🎹 🪇 🥁 🪘 🎷 🎺 🪊 🪗 🎸 🪕 🪉 🎻 🪈 🎲 ♟ 🎯 \
            🎳 🎮 🎰 🧩
            """),
        EmojiList("Travel and places","car","""
            🚗 🚕 🚙 🚌 🚎 🏎 🚓 🚑 🚒 🚐 🛻 🚚 🚛 🚜 🦯 🦽 🦼 🩼 🛴 🚲 🛵 🏍 🛺 🛞 🚨 🚔 🚍 🚘 🚖 🚡 🚠 🚟 🚃 🚋 🚞 🚝 🚄 🚅 🚈 🚂 🚆 🚇 🚊 🚉 ✈ 🛫 🛬 🛩 💺 🛰 🚀 🛸 🚁 🛶 ⛵ 🚤 🛥 🛳 ⛴ 🚢 🛟 ⚓ 🪝 ⛽ 🚧 🚦 🚥 🚏 🗺 🗿 🗽 🗼 🏰 🏯 🏟 \
            🎡 🎢 🎠 ⛲ ⛱ 🏖 🏝 🏜 🌋 ⛰ 🏔 🗻 🏕 ⛺ 🛖 🏠 🏡 🏘 🏚 🏗 🏭 🏢 🏬 🏣 🏤 🏥 🏦 🏨 🏪 🏫 🏩 💒 🏛 ⛪ 🕌 🕍 🛕 🕋 ⛩ 🛤 🛣 🗾 🎑 🏞 🌅 🌄 🌠 🎇 🎆 🌇 🌆 🏙 🌃 🌌 🌉 🌁
            """),
        EmojiList("Objects","lightbulb","""
            ⌚ 📱 📲 💻 ⌨ 🖥 🖨 🖱 🖲 🕹 🗜 💽 💾 💿 📀 📼 📷 📸 📹 🎥 📽 🎞 📞 ☎ 📟 📠 📺 📻 🎙 🎚 🎛 🧭 ⏱ ⏲ ⏰ 🕰 ⌛ ⏳ 📡 🔋 🪫 🔌 💡 🔦 🕯 🪔 🧯 🛢 💸 💵 💴 💶 💷 🪙 💰 💳 🪪 💎 🪎 ⚖ 🪜 🧰 🪛 🔧 🔨 ⚒ 🛠 ⛏ 🪏 🪚 🔩 ⚙ 🪤 🧱 ⛓ \
            ⛓‍💥 🧲 🔫 💣 🧨 🪓 🔪 🗡 ⚔ 🛡 🚬 ⚰ 🪦 ⚱ 🏺 🔮 📿 🧿 🪬 💈 ⚗ 🔭 🔬 🕳 🩻 🩹 🩺 💊 💉 🩸 🧬 🦠 🧫 🧪 🌡 🧹 🪠 🧺 🧻 🚽 🚰 🚿 🛁 🛀 🧼 🪥 🪒 🪮 🧽 🪣 🧴 🛎 🔑 🗝 🚪 🪑 🛋 🛏 🛌 🧸 🪆 🖼 🪞 🪟 🛍 🛒 🎁 🎈 🎏 🎀 🪄 🪅 🎊 🎉 \
            🎎 🪭 🏮 🎐 🪩 🧧 ✉ 📩 📨 📧 💌 📥 📤 📦 🏷 🪧 📪 📫 📬 📭 📮 📯 📜 📃 📄 📑 🧾 📊 📈 📉 🗒 🗓 📆 📅 🗑 📇 🗃 🗳 🗄 📋 📁 📂 🗂 🗞 📰 📓 📔 📒 📕 📗 📘 📙 📚 📖 🔖 🧷 🔗 📎 🖇 📐 📏 🧮 📌 📍 ✂ 🖊 🖋 ✒ 🖌 🖍 📝 ✏ 🔍 🔎 🔏 \
            🔐 🔒 🔓
            """),
        EmojiList("Symbols","heart","""
            🩷 ❤ 🧡 💛 💚 🩵 💙 💜 🖤 🩶 🤍 🤎 💔 ❤‍🔥 ❤‍🩹 ❣ 💕 💞 💓 💗 💖 💘 💝 💟 ☮ ✝ ☪ 🕉 ☸ 🪯 ✡ 🔯 🕎 ☯ ☦ 🛐 ⛎ ♈ ♉ ♊ ♋ ♌ ♍ ♎ ♏ ♐ ♑ ♒ ♓ 🆔 ⚛ 🉑 ☢ ☣ 📴 📳 🈶 🈚 🈸 🈺 🈷 ✴ 🆚 💮 🉐 ㊙ ㊗ 🈴 🈵 🈹 🈲 🅰 🅱 \
            🆎 🆑 🅾 🆘 ❌ ⭕ 🛑 ⛔ 📛 🚫 💯 💢 ♨ 🚷 🚯 🚳 🚱 🔞 📵 🚭 ❗ ❕ ❓ ❔ ‼ ⁉ 🔅 🔆 〽 ⚠ 🚸 🔱 ⚜ 🔰 ♻ ✅ 🈯 💹 ❇ ✳ ❎ 🌐 💠 Ⓜ 🌀 💤 🏧 🚾 ♿ 🅿 🛗 🈳 🈂 🛂 🛃 🛄 🛅 🛜 🚹 🚺 🚼 👨‍👩‍👦 👨‍👩‍👧‍👦 👩‍👦 👩‍👧‍👦 ⚧ 🚻 \
            🚮 🎦 📶 🈁 🔣 ℹ 🔤 🔡 🔠 🆖 🆗 🆙 🆒 🆕 🆓 0⃣ 1⃣ 2⃣ 3⃣ 4⃣ 5⃣ 6⃣ 7⃣ 8⃣ 9⃣ 🔟 🔢 #⃣ *⃣ ⏏ ▶ ⏸ ⏯ ⏹ ⏺ ⏭ ⏮ ⏩ ⏪ ⏫ ⏬ ◀ 🔼 🔽 ➡ ⬅ ⬆ ⬇ ↗ ↘ ↙ ↖ ↕ ↔ ↪ ↩ ⤴ ⤵ 🔀 🔁 🔂 🔄 🔃 🎵 🎶 ➕ ➖ ➗ ✖ \
            🟰 ♾ 💲 💱 ™️ © ® 👁‍🗨 🔚 🔙 🔛 🔝 🔜 〰 ➰ ➿ ✔ ☑ 🔘 🔴 🟠 🟡 🟢 🔵 🟣 ⚫ ⚪ 🟤 🔺 🔻 🔸 🔹 🔶 🔷 🔳 🔲 ▪ ▫ ◾ ◽ ◼ ◻ 🟥 🟧 🟨 🟩 🟦 🟪 ⬛ ⬜ 🟫 🔈 🔇 🔉 🔊 🔔 🔕 📣 📢 💬 💭 🗯 ♠ ♣ ♥ ♦ 🃏 🎴 🀄 🕐 🕑 🕒 🕓 🕔 \
            🕕 🕖 🕗 🕘 🕙 🕚 🕛 🕜 🕝 🕞 🕟 🕠 🕡 🕢 🕣 🕤 🕥 🕦 🕧
            """),
        EmojiList("Flags","flag","""
            🏳 🏴 🏴‍☠ 🏁 🚩 🏳‍🌈 🏳‍⚧ 🇺🇳 🇦🇫 🇦🇽 🇦🇱 🇩🇿 🇦🇸 🇦🇩 🇦🇴 🇦🇮 🇦🇶 🇦🇬 🇦🇷 🇦🇲 🇦🇼 🇦🇺 🇦🇹 🇦🇿 🇧🇸 🇧🇭 🇧🇩 🇧🇧 🇧🇾 🇧🇪 🇧🇿 🇧🇯 🇧🇲 🇧🇹 🇧🇴 🇧🇦 🇧🇼 🇧🇷 🇻🇬 🇧🇳 🇧🇬 🇧🇫 🇧🇮 🇰🇭 🇨🇲 🇨🇦 🇮🇨 🇨🇻 🇧🇶 🇰🇾 \
            🇨🇫 🇹🇩 🇮🇴 🇨🇱 🇨🇳 🇨🇽 🇨🇨 🇨🇴 🇰🇲 🇨🇬 🇨🇩 🇨🇰 🇨🇷 🇨🇮 🇭🇷 🇨🇺 🇨🇼 🇨🇾 🇨🇿 🇩🇰 🇩🇯 🇩🇲 🇩🇴 🇪🇨 🇪🇬 🇸🇻 🇬🇶 🇪🇷 🇪🇪 🇸🇿 🇪🇹 🇪🇺 🇫🇰 🇫🇴 🇫🇯 🇫🇮 🇫🇷 🇬🇫 🇵🇫 🇹🇫 🇬🇦 🇬🇲 🇬🇪 🇩🇪 🇬🇭 🇬🇮 🇬🇷 🇬🇱 🇬🇩 🇬🇵 \
            🇬🇺 🇬🇹 🇬🇬 🇬🇳 🇬🇼 🇬🇾 🇭🇹 🇭🇳 🇭🇰 🇭🇺 🇮🇸 🇮🇳 🇮🇩 🇮🇷 🇮🇶 🇮🇪 🇮🇲 🇮🇱 🇮🇹 🇯🇲 🇯🇵 🎌 🇯🇪 🇯🇴 🇰🇿 🇰🇪 🇰🇮 🇽🇰 🇰🇼 🇰🇬 🇱🇦 🇱🇻 🇱🇧 🇱🇸 🇱🇷 🇱🇾 🇱🇮 🇱🇹 🇱🇺 🇲🇴 🇲🇬 🇲🇼 🇲🇾 🇲🇻 🇲🇱 🇲🇹 🇲🇭 🇲🇶 🇲🇷 🇲🇺 \
            🇾🇹 🇲🇽 🇫🇲 🇲🇩 🇲🇨 🇲🇳 🇲🇪 🇲🇸 🇲🇦 🇲🇿 🇲🇲 🇳🇦 🇳🇷 🇳🇵 🇳🇱 🇳🇨 🇳🇿 🇳🇮 🇳🇪 🇳🇬 🇳🇺 🇳🇫 🇰🇵 🇲🇰 🇲🇵 🇳🇴 🇴🇲 🇵🇰 🇵🇼 🇵🇸 🇵🇦 🇵🇬 🇵🇾 🇵🇪 🇵🇭 🇵🇳 🇵🇱 🇵🇹 🇵🇷 🇶🇦 🇷🇪 🇷🇴 🇷🇺 🇷🇼 🇼🇸 🇸🇲 🇸🇹 🇨🇶 🇸🇦 🇸🇳 \
            🇷🇸 🇸🇨 🇸🇱 🇸🇬 🇸🇽 🇸🇰 🇸🇮 🇬🇸 🇸🇧 🇸🇴 🇿🇦 🇰🇷 🇸🇸 🇪🇸 🇱🇰 🇧🇱 🇸🇭 🇰🇳 🇱🇨 🇵🇲 🇻🇨 🇸🇩 🇸🇷 🇸🇪 🇨🇭 🇸🇾 🇹🇼 🇹🇯 🇹🇿 🇹🇭 🇹🇱 🇹🇬 🇹🇰 🇹🇴 🇹🇹 🇹🇳 🇹🇷 🇹🇲 🇹🇨 🇹🇻 🇺🇬 🇺🇦 🇦🇪 🇬🇧 🏴󠁧󠁢󠁥󠁮󠁧󠁿 🏴󠁧󠁢󠁳󠁣󠁴󠁿 \
            🏴󠁧󠁢󠁷󠁬󠁳󠁿 🇺🇸 🇺🇾 🇻🇮 🇺🇿 🇻🇺 🇻🇦 🇻🇪 🇻🇳 🇼🇫 🇪🇭 🇾🇪 🇿🇲 🇿🇼
            """),
    ]

    private init(_ name: String, _ icon: String, _ emoji: String) {
        self.name = name
        self.icon = icon
        // Newer ones than this iPhone knows would show as a box.
        self.emoji = emoji.split(separator:" ").map { Self.whole(String($0)) }.filter { $0.count == 1 }
    }

    /// With the sign that asks for a picture, which the list leaves out.
    static func whole(_ emoji: String) -> String {
        var all = String.UnicodeScalarView()
        let parts = Array(emoji.unicodeScalars)
        for (at,part) in parts.enumerated() {
            all.append(part)
            let next = at + 1 < parts.count ? parts[at + 1] : nil
            if part.properties.isEmoji, !part.properties.isEmojiPresentation, next?.value != 0xfe0f, next?.properties.isEmojiModifier != true { all.append("\u{fe0f}") }
        }
        return String(all)
    }

    private static let names: [(emoji: String, words: String)] = groups.flatMap { group in
        group.emoji.map { one in
            // A flag is found by the name of its country.
            let letters = one.unicodeScalars.compactMap { (0x1f1e6...0x1f1ff).contains($0.value) ? Character(Unicode.Scalar($0.value - 0x1f1e6 + 65)!) : nil }
            if letters.count == 2 { return (one,("flag " + (Locale(identifier:"en").localizedString(forRegionCode:String(letters)) ?? "")).lowercased()) }
            return (one,one.unicodeScalars.filter { $0.value != 0xfe0f && $0.value != 0x200d }.compactMap { $0.properties.name }.joined(separator:" ").lowercased())
        }
    }

    /// The signs' own names, with the words that people use for the most common ones.
    private static let other = ["thumbs up":"👍 like yes ok", "thumbs down":"👎 no dislike", "laugh":"😂 🤣 😆 😄", "love":"❤️ 😍 🥰 😘 💕", "sad":"😢 😭 😞 😔 🙁",
                                "wow":"😮 😲 🤯", "thanks":"🙏", "party":"🎉 🥳 🎊", "angry":"😠 😡 🤬", "yes":"👍 ✅ 👌", "no":"👎 ❌ 🙅", "ok":"👌 🆗 👍",
                                "cool":"😎 🆒", "cry":"😢 😭", "sorry":"🙏 😔", "happy":"😀 😊 😁", "think":"🤔", "like":"👍 ❤️", "hundred":"💯", "done":"✅ ✔️"]

    static func search(_ typed: String) -> [String] {
        let wanted = typed.lowercased().split(whereSeparator:\.isWhitespace)
        let whole = wanted.joined(separator:" ")
        guard !wanted.isEmpty else { return [] }
        let usual = other.filter { $0.key.hasPrefix(whole) }.sorted { $0.key < $1.key }.flatMap { $0.value.split(separator:" ").map(String.init).filter { $0.first?.unicodeScalars.first?.properties.isEmoji == true } }
        let found = names.filter { entry in
            let words = entry.words.split(whereSeparator:{ $0 == " " || $0 == "-" })
            return wanted.allSatisfy { part in words.contains { $0.hasPrefix(part) } }
        }.map(\.emoji)
        var seen = Set<String>()
        return (usual + found).filter { seen.insert($0).inserted }
    }
}
