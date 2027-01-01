static void Check(double actual, double expected)
{
    if (BitConverter.DoubleToInt64Bits(actual) != BitConverter.DoubleToInt64Bits(expected))
        throw new Exception($"Mismatch: {actual:R} vs {expected:R}");
}
bool fast = args.Length == 1 && args[0] == "fast";
var output = new double[2];
for (int i = 0; i < 4096; ++i)
{
    double v = i switch { 0 => -0.0, 1 => 0.0, _ => (i % 129) / 64.0 - 1.0 };
    double[] input = { v, 0.0, v, 4.0, 2.0, 1.0 + i % 8 };
    double spring = input[3] * (input[0] - input[1]);
    double desired = fast ? spring : spring - input[4] * input[2];
    double upper = input[5] < desired ? input[5] : desired;
    double torque = -input[5] > upper ? -input[5] : upper;
    NitrideConstrainedPlan.Evaluate(input, output);
    Check(output[0], torque);
    Check(output[1], desired);
    NitrideConstrainedPlan.Evaluate(input, input.AsSpan(0, 2));
    Check(input[0], torque);
    Check(input[1], desired);
}
void Reject(double[] input, string message)
{
    output[0] = 123;
    output[1] = 456;
    try {
        NitrideConstrainedPlan.Evaluate(input, output);
        throw new Exception("Expected error");
    } catch (ArithmeticException e) {
        if (!e.Message.Contains(message, StringComparison.Ordinal)) throw;
    }
    Check(output[0], 123);
    Check(output[1], 456);
}
Reject(new[] { 1.0, 0.0, 1.0, 4.0, 2.0, -1.0 }, "policy constraint 0");
Reject(new[] { 2.0, 0.0, 0.0, 4.0, 2.0, 8.0 }, "policy constraint 1");
if (!fast) Reject(new[] { 1.0, 0.0, .5, 4.0, 2.0, 0.0 }, "policy constraint 2");
Reject(new[] { 2.0, 0.0, 0.0, double.MaxValue, 2.0, 8.0 }, "nonfinite rule");
Reject(new[] { double.NaN, 0.0, 0.0, 4.0, 2.0, 8.0 }, "nonfinite input");
NitrideConstrainedPlan.Evaluate(new[] { 0.0, 0.0, 0.0, 4.0, 2.0, 8.0 }, output);
Check(output[0], 0.0);
Check(output[1], 0.0);
Console.WriteLine($"{(fast ? "fast" : "strict")}: 4096 emitted C# parity cases passed; overlapping spans, guards, output atomicity and recovery verified.");
