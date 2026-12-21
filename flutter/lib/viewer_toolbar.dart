import 'package:material_ui/material_ui.dart';

import 'touch_control.dart';

/// Always-visible bottom toolbar for touch sessions: keyboard entry, one-shot
/// modifier and quick-key chips, input-mode toggle and a zoom reset.
class ViewerTouchToolbar extends StatelessWidget {
  const ViewerTouchToolbar({
    super.key,
    required this.mode,
    required this.onMode,
    required this.stickyModifiers,
    required this.onSticky,
    required this.onQuickKey,
    required this.keyboardActive,
    required this.onKeyboard,
    required this.zoomScale,
    required this.onResetZoom,
  });

  final TouchMode mode;
  final ValueChanged<TouchMode> onMode;

  /// Live one-shot modifier nibble: shift 1, ctrl 2, alt 4, super 8.
  final int stickyModifiers;
  final ValueChanged<int> onSticky;

  /// Quick keys: 'escape' or 'tab'.
  final ValueChanged<String> onQuickKey;

  final bool keyboardActive;
  final VoidCallback onKeyboard;

  final double zoomScale;
  final VoidCallback onResetZoom;

  @override
  Widget build(BuildContext context) {
    final chips = <Widget>[
      _chip(
        context,
        tap: onKeyboard,
        selected: keyboardActive,
        message: keyboardActive ? 'Hide keyboard' : 'Show keyboard',
        icon: Icons.keyboard,
      ),
      const _Gap(),
      _chip(
        context,
        tap: () => onSticky(2),
        selected: (stickyModifiers & 2) != 0,
        message: 'Ctrl (one-shot)',
        label: 'Ctrl',
      ),
      _chip(
        context,
        tap: () => onSticky(4),
        selected: (stickyModifiers & 4) != 0,
        message: 'Alt (one-shot)',
        label: 'Alt',
      ),
      _chip(
        context,
        tap: () => onSticky(1),
        selected: (stickyModifiers & 1) != 0,
        message: 'Shift (one-shot)',
        label: 'Shift',
      ),
      _chip(
        context,
        tap: () => onSticky(8),
        selected: (stickyModifiers & 8) != 0,
        message: 'Super (one-shot)',
        label: 'Super',
      ),
      const _Gap(),
      _chip(context, tap: () => onQuickKey('escape'), selected: false, message: 'Escape', label: 'Esc'),
      _chip(context, tap: () => onQuickKey('tab'), selected: false, message: 'Tab', label: 'Tab'),
      const _Gap(),
      _chip(
        context,
        selected: false,
        tap: () =>
            onMode(mode == TouchMode.direct ? TouchMode.touchpad : TouchMode.direct),
        message: 'Input mode: ${mode == TouchMode.direct ? 'Direct' : 'Touchpad'} — tap to switch',
        icon: mode == TouchMode.direct ? Icons.touch_app : Icons.mouse,
      ),
      if (zoomScale > 1)
        _chip(context, tap: onResetZoom, selected: false, message: 'Reset zoom', icon: Icons.fit_screen),
    ];
    return Align(
      alignment: Alignment.bottomCenter,
      child: SafeArea(
        top: false,
        child: SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 8),
          child: Row(mainAxisSize: MainAxisSize.min, children: chips),
        ),
      ),
    );
  }

  Widget _chip(
    BuildContext context, {
    required VoidCallback? tap,
    required String message,
    required bool selected,
    String? label,
    IconData? icon,
  }) {
    final colors = Theme.of(context).colorScheme;
    final content = selected ? colors.onPrimaryContainer : Colors.white;
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 3),
      child: Tooltip(
        message: message,
        child: InkWell(
          borderRadius: BorderRadius.circular(18),
          onTap: tap,
          child: Container(
            height: 36,
            padding: const EdgeInsets.symmetric(horizontal: 10),
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color: selected ? colors.primaryContainer : Colors.black38,
              borderRadius: BorderRadius.circular(18),
              border: Border.all(color: selected ? colors.primary : Colors.white24),
            ),
            child: icon != null
                ? Icon(icon, color: content)
                : Text(
                    label ?? '',
                    style: TextStyle(color: content, fontWeight: FontWeight.w600),
                  ),
          ),
        ),
      ),
    );
  }
}

class _Gap extends StatelessWidget {
  const _Gap();

  @override
  Widget build(BuildContext context) => const SizedBox(width: 8);
}
