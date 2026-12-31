# Gravity MotorIntent integration fixture

The adapter is an opt-in explicit PD overlay. Gravity's
`Game3D/Ragdoll/RagdollInstance.cs` implements `ApplyMotorIntentOverlay` and
`ReapplyMotorIntentOverlay`: it calculates explicit spring torque, adds
feedforward torque and clamps the result; its articulated solver applies
`link.Kd` implicitly. The adapter owns the selected motor's Kp, Kd,
feedforward torque and limit channels, setting Kp/Kd to zero so the solver
does not apply the same spring/damper a second time. Recalculate the adapter
output from current angle/velocity at each substep, then pass the chosen motor
intent to the overlay (leave other entries empty). Do not combine with
another owner of those channels. The adapter does not replace target chasing,
gravity compensation or other existing control behavior automatically.

The fixture compiles against the actual read-only Gravity MotorIntent source
file and checks 600 60 Hz frames with eight substeps, a minimal unit-inertia
semi-implicit Euler joint, torque bounds and agreement with independent
handwritten PD. It is not a test of Gravity's articulated solver or production
controller. Actual integration requires an authorized change in Gravity and
its fast regression gate. Angles/gains use a consistent radians-based unit
system; gains and limit must be finite and nonnegative.

From the Nitride root (adjust paths and SDK to your machine):

```sh
cargo run --offline --locked --release -p nitride-gravity-controller -- "$PWD/target/semantic-graph-integration"
cp examples/gravity-controller/integration/*.cs examples/gravity-controller/integration/*.csproj target/semantic-graph-integration/
cd target/semantic-graph-integration
printf '%s\n' '{"sdk":{"version":"8.0.410","rollForward":"disable"}}' > global.json
printf '%s\n' '<configuration><packageSources><clear /></packageSources></configuration>' > NuGet.Config
dotnet build GravityIntegration.csproj -c Release --disable-build-servers --configfile NuGet.Config -p:NuGetAudit=false -p:GeneratedPlan="$PWD/NitrideNumericPlan.cs" -p:GravityMotorIntent="/path/to/Gravity/Game3D/Skills/MotorIntent.cs"
dotnet bin/Release/net8.0/GravityIntegration.dll
```

Local SDK 8.0.410, arm64, release build: zero warnings/errors; 4,800 substeps,
final position -0.4999985 rad, final velocity -0.0000029854289 rad/s,
zero calling-thread allocation bytes. The entire trajectory endpoint matches
the handwritten fixture bit-for-bit. No Gravity files or settings changed.
