"""Oracle regressions: extra observer resources must not mask real duplicates."""
import unittest
import test as harness


class ReceiverOracle(unittest.TestCase):
    def test_selects_one_resource_with_modifier_continuations(self):
        one = ('[ 15: wl_keyboard] modifiers: serial: 1\n'
               '  depressed: 00000001\n'
               '[ 15: wl_keyboard] key: serial: 2; key: 38; state: 1 (pressed)\n'
               '  sym: A (65), utf8: A\n')
        other = one.replace('15:', '18:')
        self.assertEqual(harness.keyboard_resource_log(one + other, 15), one)
        self.assertEqual(harness.keyboard_resource_log(one + other, 18), other)

    def test_keeps_real_same_resource_duplicates_and_order(self):
        press = '[ 15: wl_keyboard] key: key: 38; state: 1\n  sym: a (97)\n'
        release = press.replace('state: 1', 'state: 0')
        stream = press + press + release + release
        self.assertEqual(harness.keyboard_resource_log(stream, 15), stream)
        self.assertEqual(harness.keyboard_resource_log(stream, 16), '')

    def test_resource_id_is_not_a_regex(self):
        with self.assertRaises(ValueError):
            harness.keyboard_resource_log('', '15|18')


if __name__ == '__main__':
    unittest.main()
