#include "CityTerrainLibrary.h"
#if WITH_EDITOR
#include "Editor.h"
#include "EngineUtils.h"
#include "Landscape.h"
#include "LandscapeInfo.h"
#include "CityInstanceBatchActor.h"
#include "Components/HierarchicalInstancedStaticMeshComponent.h"
#include "Engine/Texture2D.h"
#include "Materials/Material.h"
#include "Materials/MaterialExpressionCustom.h"
#include "Materials/MaterialExpressionWorldPosition.h"
#include "Materials/MaterialExpressionTextureSample.h"
#include "AssetRegistry/AssetRegistryModule.h"
#include "Misc/FileHelper.h"
#include "Misc/PackageName.h"
#include "Misc/Paths.h"
#include "UObject/SavePackage.h"
#include "Json.h"
#endif

FString UCityTerrainLibrary::ApplyTerrain(const FString& ManifestFile)
{
#if WITH_EDITOR
    UWorld* World=GEditor?GEditor->GetEditorWorldContext().World():nullptr;
    if(!World)return TEXT("ERROR: No world");
    FString Text;if(!FFileHelper::LoadFileToString(Text,*ManifestFile))return TEXT("ERROR: No manifest");
    TSharedPtr<FJsonObject> Root;if(!FJsonSerializer::Deserialize(TJsonReaderFactory<>::Create(Text),Root))return TEXT("ERROR: Invalid JSON");
    FString TargetMap, AssetRoot=TEXT("/Game/ThirdPerson/CityGenerated/SPB_Terrain");
    const bool bShared=Root->TryGetStringField(TEXT("target_map"),TargetMap);
    if(bShared && (World->GetOutermost()->GetName()!=TargetMap ||
        !Root->TryGetStringField(TEXT("asset_root"),AssetRoot) ||
        !AssetRoot.StartsWith(TEXT("/Game/ThirdPerson/CityGenerated/Terrain/"))))
        return TEXT("ERROR: Invalid target for shared terrain");
    TArray<AActor*> Old;
    for(TActorIterator<ALandscapeProxy> It(World);It;++It)Old.Add(*It);
    // Prepare all textures/materials/heights before touching the old Landscape.
    struct FPrepared {FString Name;FVector Origin,Scale;UMaterial* Material;int32 Quads;TArray<uint16> Heights;};
    TArray<FPrepared> Prepared;
    for(const auto& Value:Root->GetArrayField(TEXT("tiles")))
    {
        auto T=Value->AsObject();FPrepared P;P.Name=T->GetStringField(TEXT("name"));P.Quads=T->GetIntegerField(TEXT("quads"));
        if(P.Quads!=504)return TEXT("ERROR: Unexpected terrain resolution");
        // Unreal is left handed: +X east, +Y south, +Z up. Original manifest
        // used north-positive Y. Reflect the whole component (not instances).
        const auto& B=T->GetArrayField(TEXT("bounds_cm"));double X0=B[0]->AsNumber(),Y0=-B[3]->AsNumber(),X1=B[2]->AsNumber(),Y1=-B[1]->AsNumber();
        double ZScale=100;
        if(bShared && (!T->TryGetNumberField(TEXT("z_scale"),ZScale) || !FMath::IsFinite(ZScale) || ZScale<=0))
            return TEXT("ERROR: Invalid terrain height scale");
        P.Origin=FVector(X0,Y0,0);P.Scale=FVector((X1-X0)/P.Quads,(Y1-Y0)/P.Quads,ZScale);
        FString HeightPath=T->GetStringField(TEXT("height_file"));
        if(FPaths::IsRelative(HeightPath))
            HeightPath=FPaths::GetPath(ManifestFile)/HeightPath;
        TArray<uint8> Bytes;if(!FFileHelper::LoadFileToArray(Bytes,*HeightPath)||Bytes.Num()!=(P.Quads+1)*(P.Quads+1)*2)return TEXT("ERROR: Invalid height data");
        P.Heights.SetNumUninitialized(Bytes.Num()/2);FMemory::Memcpy(P.Heights.GetData(),Bytes.GetData(),Bytes.Num());
        const int32 Side=P.Quads+1;
        for(int32 Y=0;Y<Side/2;++Y)for(int32 X=0;X<Side;++X)Swap(P.Heights[Y*Side+X],P.Heights[(Side-1-Y)*Side+X]);
        UTexture2D* Texture=LoadObject<UTexture2D>(nullptr,*T->GetStringField(TEXT("texture")));
        if(!Texture)return TEXT("ERROR: Missing map texture");
        const FString Path=AssetRoot/(TEXT("M_")+P.Name);
        UPackage* Package=CreatePackage(*Path);Package->FullyLoad();
        P.Material=FindObject<UMaterial>(Package,*FPackageName::GetLongPackageAssetName(Path));bool bNew=P.Material==nullptr;
        if(bNew)P.Material=NewObject<UMaterial>(Package,*FPackageName::GetLongPackageAssetName(Path),RF_Public|RF_Standalone);
        P.Material->PreEditChange(nullptr);P.Material->GetExpressionCollection().Empty();P.Material->SetShadingModel(MSM_Unlit);
        auto* Position=NewObject<UMaterialExpressionWorldPosition>(P.Material);Position->WorldPositionShaderOffset=WPT_ExcludeAllShaderOffsets;
        auto* UV=NewObject<UMaterialExpressionCustom>(P.Material);UV->OutputType=CMOT_Float2;
        UV->Code=FString::Printf(TEXT("return float2((P.x-(%.12f))/%.12f,(P.y-(%.12f))/%.12f);"),X0,X1-X0,Y0,Y1-Y0);
        UV->Inputs.Reset();FCustomInput Input;Input.InputName=TEXT("P");Input.Input.Expression=Position;UV->Inputs.Add(Input);
        auto* Sample=NewObject<UMaterialExpressionTextureSample>(P.Material);Sample->Texture=Texture;Sample->SamplerType=SAMPLERTYPE_Color;Sample->Coordinates.Expression=UV;
        for(UMaterialExpression* E:TArray<UMaterialExpression*>{Position,UV,Sample})P.Material->GetExpressionCollection().AddExpression(E);
        P.Material->GetEditorOnlyData()->EmissiveColor.Expression=Sample;P.Material->PostEditChange();
        if(bNew)FAssetRegistryModule::AssetCreated(P.Material);
        Package->MarkPackageDirty();FSavePackageArgs Save;Save.TopLevelFlags=RF_Public|RF_Standalone;
        FString File=FPackageName::LongPackageNameToFilename(Path,FPackageName::GetAssetPackageExtension());
        if(!UPackage::SavePackage(Package,P.Material,*File,Save))return TEXT("ERROR: Material save failed");
        Prepared.Add(MoveTemp(P));
    }
    for(const FPrepared& P:Prepared)
    {
        auto* Landscape=World->SpawnActor<ALandscape>(P.Origin,FRotator::ZeroRotator);
        if(!Landscape)return TEXT("ERROR: Landscape spawn failed");
        Landscape->SetActorScale3D(P.Scale);Landscape->LandscapeMaterial=P.Material;
        Landscape->Tags.Add(bShared ? FName(TEXT("CITY_TERRAIN_GEOREFERENCED")) : FName(TEXT("SPB_TERRAIN_GEOREFERENCED")));
        Landscape->SetFolderPath(bShared ? TEXT("CityImport/Terrain") : TEXT("SPB_Optimized/Terrain"));Landscape->SetActorLabel(P.Name);
        TMap<FGuid,TArray<uint16>> Heights;Heights.Add(FGuid(),P.Heights);
        TMap<FGuid,TArray<FLandscapeImportLayerInfo>> Layers;Layers.Add(FGuid(),TArray<FLandscapeImportLayerInfo>());
        Landscape->Import(FGuid::NewGuid(),0,0,P.Quads,P.Quads,1,63,Heights,nullptr,Layers,ELandscapeImportAlphamapType::Additive,TArrayView<const FLandscapeLayer>());
        Landscape->GetLandscapeInfo()->UpdateLayerInfoMap(Landscape);Landscape->MarkPackageDirty();
        UE_LOG(LogTemp,Display,TEXT("CITY_TERRAIN created %s"),*P.Name);
    }
    for(AActor* Actor:Old)World->EditorDestroyActor(Actor,true);
    if(bShared)
    {
        World->MarkPackageDirty();
        return FString::Printf(TEXT("OK: %d terrain tiles"),Prepared.Num());
    }
    for(TActorIterator<ACityInstanceBatchActor> It(World);It;++It)
    if(It->ActorHasTag(TEXT("SPB_GENERATED_TEST_V2"))&&!It->ActorHasTag(TEXT("SPB_GEO_EAST_SOUTH_UP")))
    {
        It->Modify();FVector Position=It->GetActorLocation();Position.Y=-Position.Y;
        FVector Scale=It->GetActorScale3D();Scale.Y=-Scale.Y;
        It->SetActorLocation(Position);It->SetActorScale3D(Scale);It->Tags.Add(TEXT("SPB_GEO_EAST_SOUTH_UP"));It->MarkPackageDirty();
    }
    for(TActorIterator<AActor> It(World);It;++It)
    if(It->ActorHasTag(TEXT("SPB_TEST_HELPER"))&&!It->ActorHasTag(TEXT("SPB_GEO_EAST_SOUTH_UP")))
    {FVector P=It->GetActorLocation();P.Y=-P.Y;It->SetActorLocation(P);It->Tags.Add(TEXT("SPB_GEO_EAST_SOUTH_UP"));It->MarkPackageDirty();}
    int32 Quarantined=0;
    for(const auto& Label:Root->GetArrayField(TEXT("quarantine")))
    for(TActorIterator<ACityInstanceBatchActor> It(World);It;++It)
    if(It->GetActorLabel()==Label->AsString())
    {
        It->Modify();It->Tags.AddUnique(TEXT("SPB_QUARANTINED_SOURCE"));It->bHiddenEd=true;It->SetActorHiddenInGame(true);It->SetIsTemporarilyHiddenInEditor(true);
        It->Instances->SetCollisionEnabled(ECollisionEnabled::NoCollision);It->SetFolderPath(TEXT("SPB_Quarantine"));It->MarkPackageDirty();++Quarantined;
    }
    World->MarkPackageDirty();return FString::Printf(TEXT("OK: %d terrain tiles, %d quarantined source objects"),Prepared.Num(),Quarantined);
#else
    return TEXT("ERROR: Editor only");
#endif
}
