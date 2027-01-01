static void Check(double actual, double expected)
{
    if (BitConverter.DoubleToInt64Bits(actual) != BitConverter.DoubleToInt64Bits(expected))
        throw new Exception($"Bit mismatch: {actual:R} != {expected:R}");
}
static double[] Sample(int i) => new[] {
    -1.0+(i%129)/64.0, 0.0, 0.25+(i/129%17)/64.0, 4.0, 2.0, 5.0+(i%4)
};
static double[] Outside(int i) => i switch {
    0 => new[] {-0.0,0.0,0.0,4.0,2.0,0.0},
    1 => new[] {0.0,-0.0,-0.0,4.0,2.0,-0.0},
    _ => new[] {-0.75+(i%97)/64.0,0.0,-0.25,4.0,2.0,6.0}
};
var output = new double[1];
for (int i = 0; i < 4096; ++i)
{
    foreach (bool outside in new[] {false,true})
    {
        double[] input = outside ? Outside(i) : Sample(i);
        double spring = input[3]*(input[0]-input[1]);
        double desired = spring-input[4]*input[2];
        double relative = spring < desired ? spring : desired;
        double upper = input[5] < relative ? input[5] : relative;
        double torque = -input[5] > upper ? -input[5] : upper;
        int expectedVariant = outside ? 0 : 2;
        if (NitrideUnifiedPlan.Evaluate(input,output) != expectedVariant)
            throw new Exception("Wrong variant");
        Check(output[0],torque);
        if (NitrideUnifiedPlan.Evaluate(input,input.AsSpan(0,1)) != expectedVariant)
            throw new Exception("Wrong overlapping variant");
        Check(input[0],torque);
    }
}
void Reject(double[] input,string message)
{
    output[0]=123;
    try {
        NitrideUnifiedPlan.Evaluate(input,output);
        throw new Exception("Expected error");
    } catch (ArithmeticException e) {
        if (!e.Message.Contains(message,StringComparison.Ordinal)) throw;
    }
    Check(output[0],123);
}
Reject(new[] {0.0,0.0,0.25,4.0,2.0,-1.0},"policy constraint 0");
Reject(new[] {2.0,0.0,0.25,4.0,2.0,8.0},"policy constraint 1");
Reject(new[] {0.0,0.0,1.0,4.0,2.0,8.0},"policy constraint 2");
Reject(new[] {1.0,0.0,0.25,4.0,2.0,0.0},"policy constraint 3");
Reject(new[] {2.0,0.0,0.0,double.MaxValue,2.0,8.0},File.ReadAllText("expected-failure-rule.txt").Trim());
Reject(new[] {double.NaN,0.0,0.0,4.0,2.0,8.0},"nonfinite input slot 0");
var wrong = new[] {123.0,456.0,789.0};
try {
    NitrideUnifiedPlan.Evaluate(Sample(0),wrong);
    throw new Exception("Private stages must not be public");
} catch (ArgumentException) {}
Check(wrong[0],123);
Check(wrong[1],456);
Check(wrong[2],789);
if (NitrideUnifiedPlan.Evaluate(Sample(0),output)!=2) throw new Exception("Failed recovery");
Console.WriteLine("8192 correlation C# cases passed; guard/fallback, signed zeros, overlap and failure atomicity verified.");
