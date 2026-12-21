import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:foss_rdp_client/touch_control.dart';
import 'package:foss_rdp_client/viewer_toolbar.dart';

void main() {
  testWidgets('the toolbar reports chip taps and selections', (tester) async {
    var sticky = 0;
    var mode = TouchMode.direct;
    var keyboards = 0;
    var escapes = 0;
    var resets = 0;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ViewerTouchToolbar(
            mode: mode,
            onMode: (value) => mode = value,
            stickyModifiers: sticky,
            onSticky: (bit) => sticky ^= bit,
            onQuickKey: (id) {
              if (id == 'escape') escapes++;
            },
            keyboardActive: false,
            onKeyboard: () => keyboards++,
            zoomScale: 2.0,
            onResetZoom: () => resets++,
          ),
        ),
      ),
    );
    await tester.tap(find.text('Ctrl'));
    await tester.pump();
    expect(sticky, 2);
    await tester.tap(find.text('Esc'));
    await tester.pump();
    expect(escapes, 1);
    await tester.tap(find.byTooltip('Show keyboard'));
    await tester.pump();
    expect(keyboards, 1);
    await tester.tap(find.byTooltip('Reset zoom'));
    await tester.pump();
    expect(resets, 1);
    await tester.tap(find.byTooltip('Input mode: Direct — tap to switch'));
    await tester.pump();
    expect(mode, TouchMode.touchpad);
  });

  testWidgets('the zoom reset chip hides when unzoomed', (tester) async {
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ViewerTouchToolbar(
            mode: TouchMode.direct,
            onMode: (_) {},
            stickyModifiers: 0,
            onSticky: (_) {},
            onQuickKey: (_) {},
            keyboardActive: false,
            onKeyboard: () {},
            zoomScale: 1.0,
            onResetZoom: () {},
          ),
        ),
      ),
    );
    expect(find.byTooltip('Reset zoom'), findsNothing);
  });
}
