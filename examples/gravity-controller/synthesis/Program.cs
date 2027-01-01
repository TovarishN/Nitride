static void Check(double actual, double expected)
{
    if (BitConverter.DoubleToInt64Bits(actual) != BitConverter.DoubleToInt64Bits(expected))
        throw new Exception($"Mismatch: {actual:R} vs {expected:R}");
}
var output = new double[2];
for (int i = 0; i < 4096; ++i)
{
    double[] input = i switch {
        0 => new[] { -0.0, 0.0, 0.0, 1.0, 1.0, 0.0 },
        1 => new[] { 0.0, -0.0, -0.0, 1.0, 1.0, 0.0 },
        _ => new[] { (i / 80 % 17) * .125, (i % 31) * .0625 - 1.0,
                      (i % 11) * .125 - .5, 16.0 + i / 10000 % 3, 2.0, 8.0 }
    };
    double desired = input[3] * (input[0] - input[1]) - input[4] * input[2];
    double upper = input[5] < desired ? input[5] : desired;
    double torque = -input[5] > upper ? -input[5] : upper;
    NitrideSynthesizedPlan.Evaluate(input, output);
    Check(output[0], torque);
    Check(output[1], desired);
    NitrideSynthesizedPlan.Evaluate(input, input.AsSpan(0, 2));
    Check(input[0], torque);
    Check(input[1], desired);
}
foreach (var input in new[] {
    new[] { 2.0, 0.0, 0.0, double.MaxValue, 1.0, 8.0 },
    new[] { double.NaN, 0.0, 0.0, 1.0, 1.0, 8.0 }
})
{
    output[0] = 123;
    output[1] = 456;
    try {
        NitrideSynthesizedPlan.Evaluate(input, output);
        throw new Exception("Expected nonfinite error");
    } catch (ArithmeticException) {}
    Check(output[0], 123);
    Check(output[1], 456);
}
Console.WriteLine("4096 emitted C# parity cases passed (including overlapping buffers); invalid inputs leave output unchanged.");
