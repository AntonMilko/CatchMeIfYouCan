using UnrealBuildTool;

public class RailwayPlacementEditor : ModuleRules
{
    public RailwayPlacementEditor(ReadOnlyTargetRules Target) : base(Target)
    {
        PCHUsage = PCHUsageMode.UseExplicitOrSharedPCHs;
        PrivateDependencyModuleNames.AddRange(new[] {
            "Core", "CoreUObject", "Engine", "UnrealEd", "AssetRegistry", "Landscape", "Foliage", "MeshDescription", "StaticMeshDescription", "Json"
        });
    }
}
