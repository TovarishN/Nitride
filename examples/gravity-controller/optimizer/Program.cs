static void Check(double actual, double expected)
{
    if (BitConverter.DoubleToInt64Bits(actual) != BitConverter.DoubleToInt64Bits(expected))
        throw new Exception($"Mismatch: {actual:R} vs {expected:R}");
}
static double[] Sample(int i) => i switch {
    0 => new[] { -0.0, 0.0, 0.0, 1.0, 1.0, 3.0 },
    1 => new[] { 0.0, -0.0, -0.0, 1.0, 1.0, 3.0 },
    _ => new[] { i % 33 / 64.0 - .25, i / 33 % 33 / 64.0 - .25,
                 i % 17 / 64.0 - .125, 1.0 + i % 4, i % 9 / 4.0, 3.0 + i % 6 }
};
var output = new double[2];
for (int i = 0; i < 4096; ++i)
{
    foreach (bool outside in new[] { false, true })
    {
        double[] input = Sample(i);
        if (outside) input[5] = i % 2 == 0 ? 0.0 : -0.0;
        double desired = input[3] * (input[0] - input[1]) - input[4] * input[2];
        double upper = input[5] < desired ? input[5] : desired;
        double torque = -input[5] > upper ? -input[5] : upper;
        int expectedVariant = outside ? 0 : 2;
        if (NitrideOptimizedPlan.Evaluate(input, output) != expectedVariant)
            throw new Exception("Wrong variant");
        Check(output[0], torque);
        Check(output[1], desired);
        if (NitrideOptimizedPlan.Evaluate(input, input.AsSpan(0, 2)) != expectedVariant)
            throw new Exception("Wrong overlapping variant");
        Check(input[0], torque);
        Check(input[1], desired);
    }
}
void Reject(double[] input, string message)
{
    output[0] = 123;
    output[1] = 456;
    try {
        NitrideOptimizedPlan.Evaluate(input, output);
        throw new Exception("Expected error");
    } catch (ArithmeticException e) {
        if (!e.Message.Contains(message, StringComparison.Ordinal)) throw;
    }
    Check(output[0], 123);
    Check(output[1], 456);
}
string failedTerm = File.ReadAllText("expected-failure-node.txt").Trim();
Reject(new[] { double.MaxValue, 0.0, 0.0, 1.0, 1.0, 3.0 }, $"nonfinite node {failedTerm}");
Reject(new[] { double.NaN, 0.0, 0.0, 1.0, 1.0, 3.0 }, "nonfinite input 0");
output[0] = 123;
output[1] = 456;
try {
    NitrideOptimizedPlan.Evaluate(Array.Empty<double>(), output);
    throw new Exception("Expected length error");
} catch (ArgumentException) {}
Check(output[0], 123);
Check(output[1], 456);
if (NitrideOptimizedPlan.Evaluate(Sample(0), output) != 2) throw new Exception("Failed recovery");
Console.WriteLine("8192 emitted optimized C# cases passed; selected variant, overlap, fallback failure identity, output atomicity and recovery verified.");
