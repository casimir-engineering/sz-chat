#include "backend/WinRtCentral.h"

int main() {
	const auto radio = WinBitchat::MakeRadio(WinBitchat::MakeWinRtCentral());
	// Link the actual native object and SDK import libraries. CTest never
	// runs this executable. The factory does not activate the radio.
	return (radio.start && radio.stop && radio.send && radio.mayRequest) ? 0 : 1;
}
