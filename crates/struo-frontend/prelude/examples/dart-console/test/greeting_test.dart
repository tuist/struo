import 'package:greeting/greeting.dart';
import 'package:test/test.dart';

void main() {
  test('greets the caller', () => expect(greet('Ada'), 'Hello, Ada!'));
}
