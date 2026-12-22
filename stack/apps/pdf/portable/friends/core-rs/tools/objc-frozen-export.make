# Read after the frozen tree's own Makefile by tools/objc-frozen.sh (not by this tree's friends.mk, which includes
# *.mk only): every variable and rule here is the frozen tree's, cwd its portable/. The peers whose sources live in
# this tree (FRIENDS_OBJC_PEERS, its friends/ directory) are compiled against the frozen Objective-C helper's objects
# and copied, with the frozen helper itself, to FRIENDS_OBJC_EXPORT. objc-frozen.sh passes FRIENDS_VECTORS_TOOL_DIR and
# FRIENDS_SESSION_PEER_DIR too, so the frozen tree's own rules build this tree's exporter and session peer.

FRIENDS_OBJC_PEERS ?= $(error FRIENDS_OBJC_PEERS must name the current friends/ directory)
FRIENDS_OBJC_EXPORT ?= $(error FRIENDS_OBJC_EXPORT must name the output directory)

# The dropdown e2e's helper (mac/friends/tests/ui-e2e): the helper with the e2e test hooks set from its environment.
FRIENDS_OBJC_E2E_SRCS = $(addprefix $(FRIENDS_OBJC_PEERS)/tests/e2e/,SZFriendsE2EHelperMain.m SZFriendsE2EBluetooth.m \
	SZFriendsE2ESocketStream.m SZFriendsE2EScriptedNearby.m)
FRIENDS_OBJC_E2E_FLAGS = $(PORTABLE_TEST_OPTFLAGS) $(FRIENDS_OBJC_FLAGS) $(FRIENDS_SODIUM_CFLAGS)

.PHONY: friends-objc-export
friends-objc-export: friends-vectors-tool friends-session-peer friends-links-e2e-helper $(FRIENDS_HELPER_EXE) \
		$$(FRIENDS_HELPER_OBJS) $$(FRIENDS_SERVICE_OBJS) $$(FRIENDS_CLIENT_OBJS) $$(FRIENDS_DATACHANNEL_LIBS) \
		$(FRIENDS_SODIUM_LIB) $(FRIENDS_CJSON_OBJ)
	@mkdir -p "$(FRIENDS_OBJC_EXPORT)"
	cp "$(FRIENDS_VECTORS_TOOL)" "$(FRIENDS_SESSION_PEER)" "$(FRIENDS_LINKS_E2E_HELPER)" "$(FRIENDS_OBJC_EXPORT)/"
	cp "$(FRIENDS_HELPER_EXE)" "$(FRIENDS_OBJC_EXPORT)/szfriends-objc-helper"
	clang $(PORTABLE_TEST_OPTFLAGS) $(FRIENDS_ONLINE_CFLAGS) "$(FRIENDS_OBJC_PEERS)/core-rs/tools/objc-dc-peer/SZFDataChannelPeer.m" \
		$(FRIENDS_ONLINE_TRANSPORT_SRCS) $(FRIENDS_ONLINE_LINK) -framework Foundation \
		-o "$(FRIENDS_OBJC_EXPORT)/SZFDataChannelPeer"
	@# The NAT matrix's peer starts behind its NAT through the emulator's shim beside it (@executable_path); this
	@# tree's matrix copies the peer next to its own shim.
	clang $(PORTABLE_TEST_OPTFLAGS) $(FRIENDS_C_FLAGS) -dynamiclib -install_name @executable_path/libszfnat_shim.dylib \
		"$(FRIENDS_OBJC_PEERS)/tests/nat-emulator/szfnat_shim.c" -o "$(FRIENDS_OBJC_EXPORT)/libszfnat_shim.dylib"
	clang $(PORTABLE_TEST_OPTFLAGS) $(FRIENDS_OBJC_FLAGS) $(FRIENDS_SODIUM_CFLAGS) \
		"$(FRIENDS_OBJC_PEERS)/tests/nat-emulator/SZFNATPeer.m" $(FRIENDS_SERVICE_OBJS) $(FRIENDS_CJSON_OBJ) \
		$(FRIENDS_SODIUM_LIB) $(FRIENDS_SERVICE_LIBS) -L"$(FRIENDS_OBJC_EXPORT)" -lszfnat_shim -framework Foundation \
		-framework Security -framework LocalAuthentication -framework IOKit -Wl,-dead_strip \
		-o "$(FRIENDS_OBJC_EXPORT)/szfnat-peer"
	clang $(FRIENDS_OBJC_E2E_FLAGS) $(FRIENDS_OBJC_E2E_SRCS) $(FRIENDS_HELPER_OBJS) $(FRIENDS_SERVICE_OBJS) \
		$(FRIENDS_CLIENT_OBJS) $(FRIENDS_CJSON_OBJ) $(FRIENDS_SODIUM_LIB) $(FRIENDS_SERVICE_LIBS) \
		$(FRIENDS_HELPER_FRAMEWORKS) -Wl,-dead_strip -o "$(FRIENDS_OBJC_EXPORT)/szfriends-e2e-helper"
