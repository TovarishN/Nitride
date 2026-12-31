var baseline = new BaselineNumericPlan();
var optimized = new NitrideNumericPlan();
double[] input = new double[6], direct = new double[11], oldDirect = new double[11];
ulong state = 0xa723b51c9f8d6432UL;
double Finite()
{
    while (true)
    {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        var v = BitConverter.Int64BitsToDouble(unchecked((long)state));
        if (double.IsFinite(v)) return v;
    }
}
static void Equal(ReadOnlySpan<double> a, ReadOnlySpan<double> b)
{
    if (a.Length != b.Length) throw new Exception("length mismatch");
    for (int i = 0; i < a.Length; ++i)
        if (BitConverter.DoubleToInt64Bits(a[i]) != BitConverter.DoubleToInt64Bits(b[i]))
            throw new Exception($"bit mismatch at {i}");
}
for (int i = 0; i < 4096; ++i)
{
    double v = i switch { 0 => 0.0, 1 => -0.0, 2 => double.MaxValue, 3 => -double.MaxValue, 4 => double.Epsilon, _ => Finite() };
    input[0] = v; input[1] = Finite(); input[2] = Finite(); input[3] = 0.0; input[4] = 0.0; input[5] = v;
    var a = baseline.Evaluate(input);
    var b = optimized.Evaluate(input);
    NitrideNumericPlan.EvaluateDirect(input, direct);
    BaselineNumericPlan.EvaluateDirect(input, oldDirect);
    Equal(a, b); Equal(a, direct); Equal(a, oldDirect);
    Equal(baseline.Values, optimized.Values);
    if (!baseline.Computed.SequenceEqual(optimized.Computed)) throw new Exception("trace mismatch");
}
input[0] = 2.0; input[2] = 2.0; input[3] = double.MaxValue; input[4] = double.MaxValue;
static string Failure(Action action)
{
    try { action(); }
    catch (ArithmeticException e) { return e.Message; }
    throw new Exception("expected arithmetic failure");
}
var expected = Failure(() => baseline.Evaluate(input));
if (Failure(() => optimized.Evaluate(input)) != expected ||
    Failure(() => NitrideNumericPlan.EvaluateDirect(input, direct)) != expected ||
    Failure(() => BaselineNumericPlan.EvaluateDirect(input, oldDirect)) != expected)
    throw new Exception("failure order differs");
Console.WriteLine($"C# rewrite parity cases=4096 cached/direct trace and failure order passed: {expected}");
