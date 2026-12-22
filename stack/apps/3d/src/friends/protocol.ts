// The Shenzhen Friends view contract as the panel reads it: PROTOCOL.md § Schemas (shenzhen-pdf, the commit
// friends.lock pins). The helper decides and the panel renders, so these are display-ready values; every field is
// read defensively because unknown is ignored, never fatal, and fields from later minors may be absent.

export type Avatar = {
  kind: "animal" | "image" | "placeholder";
  initials: string;
  color: string;
  set?: number;
  index?: number;
  path?: string;
};
export type Route = {
  kind: "local" | "online" | "connecting" | "offline" | "none" | string;
  method:
    "lan" | "p2p_wifi" | "bluetooth" | "internet" | "relay" | string | null;
  label: string | null;
  /** the methods connected now, the session's first, then its lanes' (ADR 0027); absent from older helpers */
  carried?: string[];
  /** an Internet or relay route in `carried` through this side's VPN (`ours`) or the other side's (`theirs`) */
  vpn?: { ours: boolean; theirs: boolean } | null;
  /** the methods that moved file bytes in the last moments: the only icons drawn in their colours; absent while idle */
  moving?: string[];
  /** what moves now in words ("Sending over Bluetooth"), the icons' tooltip while `moving` has any */
  moving_label?: string | null;
  /** every route a link is up on now, in the route order, carrying (file data or acknowledgements in the last 2 s) or
   * idle; drawn instead of `carried` and `moving` when present; absent from older helpers */
  live_routes?: { method: string; state: "carrying" | "idle" | string }[];
};
/** How a person nearby was found right now (client capability nearby.found): each method that sees them, in the
 * order lan, p2p_wifi, bluetooth, and the words for them ("Local network and Bluetooth"). */
export type Found = {
  methods: ("lan" | "p2p_wifi" | "bluetooth" | string)[];
  label: string;
};
export type Arm = {
  label: string;
  accessibility_label: string;
  seconds: number;
};
/** A checkbox in a confirmation, unticked at first; ticked, the intent also carries `field: true`. */
export type ConfirmOption = {
  label: string;
  field: "delete_history" | string;
};
export type Confirm = {
  title: string;
  body: string;
  confirm_label: string;
  cancel_label: string;
  destructive: boolean;
  option?: ConfirmOption | null;
};
export type Action = {
  action: string;
  label: string;
  style: "primary" | "secondary" | "link" | "destructive" | string;
  note?: string | null;
  confirm?: Confirm | null;
  arm?: Arm | null;
  path?: string;
  settings_target?: string;
  friends_id?: string;
  identity_key?: string;
  name?: string;
  payload?: string;
  link_id?: string;
  device_id?: string;
  join_id?: string;
  /** dismiss_banner: the banner it dismisses (id_changed when absent). */
  kind?: string;
  /** reset_friends only: what the view shows once the reset succeeded (open_join). Never sent. */
  then?: string | null;
};
/** Using the person's existing profile here (PROTOCOL.md § Joining, Offering it). */
export type JoinOffer = { note: string; action: Action };
export type Segment = {
  text: string;
  url?: string;
  emphasis?: boolean;
  match?: boolean;
  mention?: number;
};
export type Back = {
  badge_count: number;
  badge_label: string;
  accessibility_label: string;
};
export type Footer = {
  avatar: Avatar;
  name: string | null;
  name_placeholder: string;
  id_label: string;
  id_note: string | null;
  friends_id: string;
  add_label: string;
};
export type Empty = { kind?: string; title: string; body: string | null };
export type RowAction = {
  action: "accept_request" | "decline_request" | "block" | string;
  icon: "accept" | "decline" | "block" | string;
  /** The word the button shows (Accept, Decline); null: the icon alone (Block). */
  title?: string | null;
  label: string;
  arm: Arm | null;
};
export type ListRow = {
  conversation_id: string;
  avatar: Avatar;
  title: string;
  subtitle: string;
  time_label: string;
  route: Route;
  unread: boolean;
  waiting: { kind: string; label: string } | null;
  blocked: boolean;
  id_confirmed: boolean;
  id_confirmed_label: string | null;
  style: "normal" | "muted" | string;
  drop_label: string | null;
  drop_refusal: string | null;
  accessibility_label: string;
  actions: RowAction[];
  request_direction?: "incoming" | "outgoing";
  unconfirmed_answer?: boolean;
  /** With the client capability list.menu: what right-click or a long press on the row offers (Remove). */
  menu?: Action[];
  /** With the client capability nearby.found: how a friend nearby was found; null while not nearby. */
  found?: Found | null;
  mentionable?: boolean;
  kind?: "person" | "you" | string;
};
export type JoinRequest = {
  join_id: string;
  state: "waiting" | "approved" | string;
  title: string;
  subtitle: string;
  code: string | null;
  code_accessibility_label: string | null;
  code_note: string | null;
  actions: Action[];
  accessibility_label: string;
};
export type ListData = {
  query: string;
  banner: {
    kind: "id_changed" | "notifications" | string;
    text: string;
    action: Action | null;
    /** notifications: Not Now (dismiss_banner with its kind). */
    dismiss?: Action | null;
  } | null;
  name_prompt: {
    title: string;
    placeholder: string;
    note: string;
  } | null;
  rows: ListRow[];
  empty: Empty | null;
  footer: Footer;
  state?: "normal" | "device_removed" | string;
  removed?: { title: string; body: string; action: Action } | null;
  join_requests?: JoinRequest[];
  join?: JoinOffer | null;
};
export type MethodState = { method: string; state: string; label: string };
export type NearbyPerson = {
  nearby_id: string | null;
  conversation_id: string | null;
  avatar: Avatar;
  title: string;
  subtitle: string;
  status_label: string | null;
  action: Action | null;
  accessibility_label: string;
  /** With the client capability nearby.found: how this person was found. */
  found?: Found | null;
};
export type NearbyData = {
  query: string;
  visibility: {
    state: "hidden" | "visible" | "unavailable" | string;
    title: string | null;
    body: string | null;
    remaining_label: string | null;
    remaining_accessibility_label: string | null;
    deadline: string | null;
    action: Action | null;
  };
  methods: MethodState[];
  alert: { title: string; body: string; action: Action | null } | null;
  note: { text: string; action: Action | null } | null;
  status: { kind: string; label: string } | null;
  people: NearbyPerson[];
  empty: Empty | null;
  footer: Footer;
};
export type FileInfo = {
  name: string;
  kind_label: string;
  size_label: string;
  size_bytes: number;
  path: string | null;
  type_identifier: string | null;
  extension: string | null;
};
export type Thumbnail = {
  path: string;
  width: number;
  height: number;
  source: string;
};
export type Mention = {
  url: string;
  kind: "friend" | "you" | "stranger" | string;
  label: string;
  tooltip: string | null;
  conversation_id: string | null;
  card: {
    title: string;
    id_label: string;
    status_label: string | null;
    conversation_id: string | null;
    actions: Action[];
  } | null;
};
/** PROTOCOL.md type.progress; the fields after the first three come with the capability transfers.progress. */
/** One route's share of a split bar: PROTOCOL.md type.transfer_segment. */
export type RouteSegment = { method: string; fraction: number };
export type TransferProgress = {
  fraction: number;
  determinate: boolean;
  accessibility_label: string;
  routes?: { method: string; active: boolean; label: string }[];
  segments?: RouteSegment[];
  amount_label?: string;
  time_left_label?: string | null;
  detail_label?: string | null;
  finishing?: boolean;
};
export type Item = {
  kind: "day" | "message" | "transfer" | "event" | string;
  item_id: string;
  label?: string;
  time_label?: string | null;
  direction?: "in" | "out";
  text?: string;
  text_format?: string;
  segments?: Segment[];
  status?: { state: string; label: string } | null;
  assistant_label?: string | null;
  transfer_id?: string;
  file?: FileInfo;
  meta_label?: string;
  state?: string;
  status_label?: string;
  route_note?: string | null;
  /** a transfer copying here from another of the person's computers: the route it comes by */
  route?: Route | null;
  progress?: TransferProgress | null;
  /** capability transfers.progress: how a delivered, received, cancelled or failed file went through, each fraction of
   * the whole file; absent or empty when the helper kept none, and then no bar is drawn */
  route_segments?: RouteSegment[];
  thumbnail?: Thumbnail | null;
  actions?: Action[];
  mentions?: Mention[];
  highlighted: boolean;
  accessibility_label: string;
};
export type Composer = {
  visible: boolean;
  enabled: boolean;
  placeholder: string;
  hint: Segment[];
  send_label: string;
  note: string | null;
  accepts_drops: boolean;
  max_text_bytes: number;
  mention_note?: string | null;
};
export type RequestCard = {
  direction: "incoming" | "outgoing" | string;
  avatar: Avatar;
  title: string;
  subtitle: string;
  code_prompt: string | null;
  comparison_code: string | null;
  comparison_code_accessibility_label: string | null;
  actions: Action[];
  footnote: string | null;
};
export type ConversationData = {
  conversation_id: string;
  header: {
    title: string;
    subtitle: string | null;
    route: Route;
    avatar: Avatar;
    details_available: boolean;
    accessibility_label: string;
  };
  back: Back;
  search_placeholder: string;
  has_earlier: boolean;
  items: Item[];
  highlight_item_id: string | null;
  request: RequestCard | null;
  composer: Composer;
};
export type DetailsData = {
  conversation_id: string;
  title: string;
  back: Back;
  avatar: Avatar;
  route: Route;
  friends_id: string | null;
  id_label: string | null;
  id_confirmed: boolean;
  id_confirmed_label: string | null;
  copy_id_accessibility_label: string | null;
  verification: {
    state: string;
    label: string;
    body: string | null;
    comparison_code: string | null;
    action: Action | null;
  };
  auto_accept: {
    available: boolean;
    enabled: boolean;
    title: string;
    body: string;
  };
  received: { label: string; count: number; action: Action | null } | null;
  key_change: { title: string; body: string; actions: Action[] } | null;
  actions: Action[];
};
export type DeviceRow = {
  device_id: string;
  name: string;
  system: string;
  last_connected: string;
  detail: string;
  this_computer: boolean;
  state: string;
  /** how another computer is connected now; kind none on this computer's row (PROTOCOL.md § Devices) */
  route?: Route;
  accessibility_label: string;
  rename: {
    label: string;
    placeholder: string;
    button_label: string;
    max_bytes: number;
  } | null;
  remove: Action | null;
};
export type ProfileData = {
  title: string;
  back: Back;
  name: {
    label: string;
    value: string | null;
    placeholder: string;
    max_length: number;
  };
  picture: {
    avatar: Avatar;
    choose_label: string;
    own_picture_label: string;
    animal_set: number;
    selected_index: number | null;
  };
  id: {
    label: string;
    friends_id: string;
    state: string;
    note: string;
    copy_label: string;
    qr_label: string | null;
    qr_payload: string | null;
  };
  add: {
    label: string;
    placeholder: string;
    button_label: string;
    hint: string;
  };
  links?: {
    title: string;
    friend: {
      label: string;
      url: string;
      note: string;
      copy_label: string;
      reset: Action;
    };
    downloads_label: string;
    downloads_empty: string | null;
    downloads: {
      link_id: string;
      file_name: string;
      downloads_label: string;
      expires_label: string;
      revoke: Action;
    }[];
  } | null;
  devices?: {
    title: string;
    /** How to add another computer or phone; null on a removed computer. */
    add?: { title: string; steps: string[]; friends_id: string } | null;
    rows: DeviceRow[];
  } | null;
};
export type SettingsData = {
  name: {
    label: string;
    note: string;
    value: string | null;
    placeholder: string;
  };
  id: { label: string; note: string; friends_id: string; copy_label: string };
  received: {
    label: string;
    /** With the helper capability received.folder: the folder's name ("Downloads"). */
    value?: string;
    /** "" on a computer, where no note shows. */
    note: string;
    path?: string | null;
    action: Action | null;
    /** choose_received_folder (Change…), null where the folder cannot be changed. */
    change?: Action | null;
  };
  auto_accept: {
    label: string;
    note: string;
    action_label: string;
    friends: {
      conversation_id: string;
      title: string;
      avatar: Avatar;
      enabled: boolean;
    }[];
  };
  history: {
    label: string;
    note: string;
    action_label: string;
    confirm: Confirm;
  };
  /** Null in a guest app (`friends.guest`): the app holding Friends on the phone offers it. */
  reset: {
    label: string;
    note: string;
    action_label: string;
    confirm: Confirm;
  } | null;
  /** While offered: using the person's existing profile here. */
  join?: { label: string; note: string; action: Action };
  /** With the helper capability notifications: this device's notification switches (PROTOCOL.md § Notifications). */
  notifications?: NotificationSettings | null;
};
export type NotificationSwitch = { label: string; value: boolean };
export type NotificationSettings = {
  label: string;
  enabled: NotificationSwitch;
  preview: NotificationSwitch & { note: string };
  /** The permission's state, or the iPhone note; "" when there is nothing to say. */
  note: string;
  /** allow_notifications, or open_settings with settings_target notifications. */
  action: Action | null;
  /** Android hosts with background.reachable: Stay reachable in the background. */
  background?: (NotificationSwitch & { note: string }) | null;
  /** Android phones: Use mobile data (beside Wi-Fi too; off, never over mobile data). */
  mobile_data?: (NotificationSwitch & { note: string }) | null;
};
export type JoinData = {
  state: string;
  title: string;
  message: string | null;
  friends_id: string | null;
  id_field: { placeholder: string; button: string } | null;
  code_field: {
    length: number;
    placeholder: string;
    button: string;
    enabled: boolean;
  } | null;
  error: string | null;
  actions: Action[];
  /** checking and joined, while a session with another of the person's computers is live */
  route?: Route | null;
};
export type BadgeData = {
  count: number;
  label: string;
  accessibility_label: string;
};
export type LinkCard = {
  kind: "friend" | "download" | string;
  title: string;
  subtitle: string | null;
  note: string | null;
  avatar: Avatar | null;
  actions: Action[];
};
export type SearchResult = {
  conversation_id: string;
  message_id: string;
  conversation_title: string;
  avatar: Avatar;
  sender_label: string;
  time_label: string;
  excerpt: Segment[];
};

export type ReplyError = {
  code: string;
  message: string | null;
  retryable: boolean;
  details: Record<string, unknown>;
};
export type Reply = {
  type: "reply";
  re: string | null;
  ok: boolean;
  result?: Record<string, unknown>;
  error?: ReplyError;
};
export type Snapshot = {
  type: "snapshot";
  subscription: string;
  view: string;
  rev: number;
  data: unknown;
};

/** welcome.strings: the static labels (PROTOCOL.md § Static strings). Views show nothing when a key is absent. */
export type Strings = Partial<Record<string, string>>;

export type FriendsStatus = {
  available: boolean;
  enabled: boolean;
  attached: boolean;
  state:
    | "idle"
    | "connecting"
    | "handshaking"
    | "ready"
    | "waiting"
    | "incompatible"
    // Tauri: not ready for a while, or stopped by security software or an administrator run; `text` says what to do.
    | "unavailable"
    | string;
  /** The client library's line for this state ("Starting Friends…"), "" when nothing needs saying. */
  text: string;
  strings: Strings | null;
  capabilities: string[];
  limits: Record<string, number> | null;
  badge: BadgeData | null;
};
/** The `received` view: files received here, newest first (helper capability received.folder). */
export type ReceivedData = {
  files: {
    transfer_id: string;
    path: string;
    file_name: string;
    received_at: number;
    source: "friend" | "link" | "device";
  }[];
};
