import 'package:greeting/greeting.dart';

void main(List<String> args) {
  print(greet(args.isEmpty ? 'world' : args.first));
}
