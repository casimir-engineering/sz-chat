#include "ChatPreview.h"

#include <QtCore/QFileInfo>
#include <QtGui/QCursor>
#include <QtWidgets/QWidget>

#import <AppKit/AppKit.h>

namespace ChatPreview {

// The Mac’s own sheet with AirDrop, Mail and the rest.
// As its owner knows it, not the network’s form of it.
QString computerName() {
	return QString::fromNSString(NSHost.currentHost.localizedName).trimmed();
}

bool share(QWidget *parent, const QString &path, const QString &words) {
	if (!QFileInfo(path).isFile()) return false;
	NSView *view = (__bridge NSView*)reinterpret_cast<void*>(parent->window()->winId());
	const auto place = parent->window()->mapFromGlobal(QCursor::pos());
	const auto y = view.isFlipped ? place.y() : view.bounds.size.height - place.y();
	NSURL *file = [NSURL fileURLWithPath:path.toNSString()];
	NSSharingServicePicker *picker = [[NSSharingServicePicker alloc] initWithItems:words.isEmpty() ? @[ file ] : @[ file, words.toNSString() ]];
	[picker showRelativeToRect:NSMakeRect(place.x(), y, 1, 1) ofView:view preferredEdge:NSRectEdgeMaxY];
	return true;
}

}
