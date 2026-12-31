static void Check(double actual, double expected)
{
    if (BitConverter.DoubleToInt64Bits(actual) != BitConverter.DoubleToInt64Bits(expected))
        throw new Exception($"Mismatch: {actual:R} vs {expected:R}");
}
static double[] Sample(int i) => new[] { .875 + i % 9 / 64.0, 0.0, .875 + i / 9 % 9 / 64.0, 4.0, 2.0, 5.0 + i % 4 };
static double[] Outside(int i) {
    if (i == 0) return new[] { -0.0, 0.0, 0.0, 4.0, 2.0, 0.0 };
    if (i == 1) return new[] { 0.0, -0.0, -0.0, 4.0, 2.0, -0.0 };
    var input = Sample(i);
    input[5] = 1.0;
    return input;
}
string mode = args.Length == 1 ? args[0] : "strict";
bool fast = mode == "fast";
var output = new double[1];
for (int i = 0; i < 4096; ++i)
{
    foreach (bool outside in new[] { false, true })
    {
        double[] input = outside ? Outside(i) : Sample(i);
        double spring = input[3] * (input[0] - input[1]);
        double desired = fast ? spring : spring - input[4] * input[2];
        double upper = input[5] < desired ? input[5] : desired;
        double torque = -input[5] > upper ? -input[5] : upper;
        int expectedVariant = outside ? 0 : 2;
        if (NitrideUnifiedPlan.Evaluate(input, output) != expectedVariant)
            throw new Exception("Wrong variant");
        Check(output[0], torque);
        if (NitrideUnifiedPlan.Evaluate(input, input.AsSpan(0, 1)) != expectedVariant)
            throw new Exception("Wrong overlapping variant");
        Check(input[0], torque);
    }
}
void Reject(double[] input, string message)
{
    output[0] = 123;
    try {
        NitrideUnifiedPlan.Evaluate(input, output);
        throw new Exception("Expected error");
    } catch (ArithmeticException e) {
        if (!e.Message.Contains(message, StringComparison.Ordinal)) throw;
    }
    Check(output[0], 123);
}
Reject(new[] { 1.0, 0.0, 1.0, 4.0, 2.0, -1.0 }, "policy constraint 0");
Reject(new[] { 2.0, 0.0, 0.0, 4.0, 2.0, 8.0 }, "policy constraint 1");
if (!fast) Reject(new[] { 1.0, 0.0, .5, 4.0, 2.0, 0.0 }, "policy constraint 2");
if (mode == "wide") Reject(new[] { 1.5, 0.0, .875, 4.0, 2.0, 5.0 }, "policy constraint 1");
Reject(new[] { 2.0, 0.0, 0.0, double.MaxValue, 2.0, 8.0 }, File.ReadAllText("expected-failure-rule.txt").Trim());
Reject(new[] { double.NaN, 0.0, 0.0, 4.0, 2.0, 8.0 }, "nonfinite input slot 0");
var wrong = new[] { 123.0, 456.0, 789.0 };
try {
    NitrideUnifiedPlan.Evaluate(Sample(0), wrong);
    throw new Exception("Hidden stages must not be public outputs");
} catch (ArgumentException) {}
Check(wrong[0], 123);
Check(wrong[1], 456);
Check(wrong[2], 789);
if (NitrideUnifiedPlan.Evaluate(Sample(0), output) != 2) throw new Exception("Failed recovery");
Console.WriteLine($"{mode}: 8192 unified C# cases passed; private roots, guard/fallback identity, overlapping buffers and output atomicity verified.");
