using System.Diagnostics;
using System.Runtime.CompilerServices;

static void Sample(int step, Span<double> input)
{
    input[0] = (step / 80 % 17) * 0.125;
    input[1] = (step % 31) * 0.0625 - 1.0;
    input[2] = (step % 11) * 0.125 - 0.5;
    input[3] = 16.0 + step / 10000 % 3;
    input[4] = 2.0;
    input[5] = 8.0;
}

// Equivalent handwritten controller with the same ordered arithmetic and tie policy.
[MethodImpl(MethodImplOptions.NoInlining)]
static double Handwritten(ReadOnlySpan<double> input)
{
    double desired = input[3] * (input[0] - input[1]) - input[4] * input[2];
    double upper = input[5] < desired ? input[5] : desired;
    return -input[5] > upper ? -input[5] : upper;
}

static void Require(bool condition, string message)
{
    if (!condition) throw new Exception(message);
}

var plan = new NitrideNumericPlan();
Span<double> input = stackalloc double[6];
Span<double> output = stackalloc double[1];
for (int step = 0; step < 1_000_000; step++)
{
    Sample(step, input);
    NitrideNumericPlan.EvaluateDirect(input, output);
    Require(BitConverter.DoubleToInt64Bits(output[0]) == BitConverter.DoubleToInt64Bits(Handwritten(input)), "direct value mismatch");
    Require(BitConverter.DoubleToInt64Bits(plan.Evaluate(input)[0]) ==
        BitConverter.DoubleToInt64Bits(Handwritten(input)), "value mismatch");
}
_ = plan.Evaluate(input);
foreach (bool computed in plan.Computed) Require(!computed, "unchanged input recomputed");
input[1] = double.NaN;
try { _ = plan.Evaluate(input); throw new Exception("accepted NaN"); }
catch (ArgumentException) { Require(!plan.Valid, "failed run remained valid"); }
Sample(3, input);
_ = plan.Evaluate(input);
foreach (bool computed in plan.Computed) Require(computed, "failure did not clear cache");
input[3] = double.MaxValue;
input[0] = 3.0;
try { _ = plan.Evaluate(input); throw new Exception("accepted overflow"); }
catch (ArithmeticException) { Require(!plan.Valid, "failed run remained valid"); }
output[0] = 123.0;
try { NitrideNumericPlan.EvaluateDirect(input, output); throw new Exception("accepted direct overflow"); }
catch (ArithmeticException) { Require(output[0] == 123.0, "direct failure changed output"); }
Sample(3, input);
double expected = Handwritten(input);
NitrideNumericPlan.EvaluateDirect(input, input[..1]);
Require(input[0] == expected, "overlapping output changed inputs");

static (double sum, long ns, long allocated) Benchmark(NitrideNumericPlan plan, int mode)
{
    Span<double> input = stackalloc double[6];
    Span<double> output = stackalloc double[1];
    double sum = 0;
    long before = GC.GetAllocatedBytesForCurrentThread();
    long start = Stopwatch.GetTimestamp();
    for (int step = 0; step < 1_000_000; step++)
    {
        Sample(step, input);
        if (mode == 0) sum += plan.Evaluate(input)[0];
        else if (mode == 1) { NitrideNumericPlan.EvaluateDirect(input, output); sum += output[0]; }
        else sum += Handwritten(input);
    }
    long elapsed = Stopwatch.GetTimestamp() - start;
    long allocated = GC.GetAllocatedBytesForCurrentThread() - before;
    return (sum, (long)(elapsed * (1_000_000_000.0 / Stopwatch.Frequency)), allocated);
}
_ = Benchmark(plan, 0);
_ = Benchmark(plan, 1);
_ = Benchmark(plan, 2);
for (int pair = 0; pair < 3; pair++)
{
    var generated = Benchmark(plan, 0);
    var direct = Benchmark(plan, 1);
    var handwritten = Benchmark(plan, 2);
    Require(generated.sum == handwritten.sum && direct.sum == handwritten.sum, "checksum mismatch");
    Require(generated.allocated == 0 && direct.allocated == 0 && handwritten.allocated == 0, "steady-state allocation");
    Console.WriteLine($"csharp generated steps=1000000 checksum={generated.sum:R} elapsed_ns={generated.ns} allocations_bytes={generated.allocated}");
    Console.WriteLine($"csharp direct steps=1000000 checksum={direct.sum:R} elapsed_ns={direct.ns} allocations_bytes={direct.allocated}");
    Console.WriteLine($"csharp handwritten steps=1000000 checksum={handwritten.sum:R} elapsed_ns={handwritten.ns} allocations_bytes={handwritten.allocated}");
}
Console.WriteLine("C# bitwise parity passed for 1000000 steps");
