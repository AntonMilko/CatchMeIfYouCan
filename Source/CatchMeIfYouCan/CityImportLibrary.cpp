#include "CityImportLibrary.h"
#include "CityInstanceBatchActor.h"
#include "Components/HierarchicalInstancedStaticMeshComponent.h"
#include "Engine/StaticMesh.h"
#include "Engine/World.h"
#include "Json.h"
#include "Misc/FileHelper.h"
#if WITH_EDITOR
#include "Editor.h"
#include "EngineUtils.h"
#include "AssetRegistry/AssetRegistryModule.h"
#include "Misc/PackageName.h"
#include "StaticMeshAttributes.h"
#include "MeshDescription.h"
#include "UObject/Package.h"
#include "UObject/SavePackage.h"
#include "Materials/Material.h"
#include "Materials/MaterialInstanceConstant.h"
#include "Materials/MaterialExpressionCustom.h"
#include "Materials/MaterialExpressionWorldPosition.h"
#include "Materials/MaterialExpressionPixelNormalWS.h"
#include "Materials/MaterialExpressionScalarParameter.h"
#include "PhysicsEngine/BodySetup.h"
#include "PhysicsEngine/AggregateGeom.h"
#include "LandscapeProxy.h"
#endif

#if WITH_EDITOR
static UMaterial* PrepareCityWorldMaterial()
{
    const FString Path=TEXT("/Game/ThirdPerson/CityGenerated/SPB_Test/M_CityWorldGrid");
    UPackage* Package=CreatePackage(*Path);Package->FullyLoad();
    UMaterial* Material=FindObject<UMaterial>(Package,TEXT("M_CityWorldGrid"));
    const bool bNew=!Material;
    if(bNew) Material=NewObject<UMaterial>(Package,TEXT("M_CityWorldGrid"),RF_Public|RF_Standalone);
    Material->PreEditChange(nullptr);
    Material->GetExpressionCollection().Empty();
    auto* Position=NewObject<UMaterialExpressionWorldPosition>(Material);
    Position->WorldPositionShaderOffset=WPT_ExcludeAllShaderOffsets;
    auto* Normal=NewObject<UMaterialExpressionPixelNormalWS>(Material);
    auto* Size=NewObject<UMaterialExpressionScalarParameter>(Material);
    Size->ParameterName=TEXT("GridCellSizeCm");Size->DefaultValue=100.f;
    auto* Grid=NewObject<UMaterialExpressionCustom>(Material);
    Grid->OutputType=CMOT_Float3;
    // A surface-aligned metric checker, independent of UVs, instance scale and
    // actor origin. Analytic pixel integration prevents distant checker shimmer.
    Grid->Code=TEXT(R"(
float3 n=normalize(N);
float3 tangent=abs(n.z)>0.999 ? float3(1,0,0) : normalize(cross(float3(0,0,1),n));
float3 bitangent=normalize(cross(n,tangent));
float2 uv=float2(dot(P,tangent),dot(P,bitangent))/max(CellSize,1.0);
float2 width=max(fwidth(uv),0.0001);
float2 a=uv-width*0.5, b=uv+width*0.5;
float2 ia=floor(a*0.5)+max(frac(a*0.5)*2-1,0);
float2 ib=floor(b*0.5)+max(frac(b*0.5)*2-1,0);
float2 average=saturate((ib-ia)/width);
float checker=average.x+average.y-2*average.x*average.y;
return lerp(float3(0.18,0.18,0.18),float3(0.32,0.32,0.32),checker);
)");
    Grid->Inputs.Reset();
    auto Input=[&](const TCHAR* Name,UMaterialExpression* Expression){FCustomInput I;I.InputName=Name;I.Input.Expression=Expression;Grid->Inputs.Add(I);};
    Input(TEXT("P"),Position);Input(TEXT("N"),Normal);Input(TEXT("CellSize"),Size);
    for(UMaterialExpression* E:TArray<UMaterialExpression*>{Position,Normal,Size,Grid}) Material->GetExpressionCollection().AddExpression(E);
    Material->GetEditorOnlyData()->BaseColor.Expression=Grid;
    Material->GetEditorOnlyData()->Roughness.Constant=0.85f;
    Material->SetMaterialUsage(MATUSAGE_InstancedStaticMeshes);
    Material->PostEditChange();
    if(bNew) FAssetRegistryModule::AssetCreated(Material);
    Package->MarkPackageDirty();FSavePackageArgs Save;Save.TopLevelFlags=RF_Public|RF_Standalone;
    const FString File=FPackageName::LongPackageNameToFilename(Path,FPackageName::GetAssetPackageExtension());
    return UPackage::SavePackage(Package,Material,*File,Save) ? Material : nullptr;
}
#endif

FString UCityImportLibrary::InspectCurrentWorld()
{
#if WITH_EDITOR
    UWorld* World=GEditor ? GEditor->GetEditorWorldContext().World() : nullptr;
    if(!World) return TEXT("{\"error\":\"No editor world\"}");
    TSharedPtr<FJsonObject> Out=MakeShared<FJsonObject>();
    Out->SetBoolField(TEXT("world_partition"),World->GetWorldPartition()!=nullptr);
    TArray<TSharedPtr<FJsonValue>> Landscapes;
    for(TActorIterator<ALandscapeProxy> It(World);It;++It)
    {
        FVector Origin,Extent;It->GetActorBounds(false,Origin,Extent);
        TSharedPtr<FJsonObject> L=MakeShared<FJsonObject>();L->SetStringField(TEXT("name"),It->GetActorLabel());
        L->SetArrayField(TEXT("center"),{MakeShared<FJsonValueNumber>(Origin.X),MakeShared<FJsonValueNumber>(Origin.Y),MakeShared<FJsonValueNumber>(Origin.Z)});
        L->SetArrayField(TEXT("extent"),{MakeShared<FJsonValueNumber>(Extent.X),MakeShared<FJsonValueNumber>(Extent.Y),MakeShared<FJsonValueNumber>(Extent.Z)});
        Landscapes.Add(MakeShared<FJsonValueObject>(L));
    }
    Out->SetArrayField(TEXT("landscapes"),Landscapes);
    FString Result;auto Writer=TJsonWriterFactory<>::Create(&Result);FJsonSerializer::Serialize(Out.ToSharedRef(),Writer);return Result;
#else
    return TEXT("{\"error\":\"Editor only\"}");
#endif
}

FString UCityImportLibrary::ImportManifest(const FString& ManifestFile)
{
#if WITH_EDITOR
    UWorld* World=GEditor ? GEditor->GetEditorWorldContext().World() : nullptr;
    if(!World) return TEXT("ERROR: No editor world");
    FString Text;if(!FFileHelper::LoadFileToString(Text,*ManifestFile)) return TEXT("ERROR: Cannot read manifest");
    TSharedPtr<FJsonObject> Root;if(!FJsonSerializer::Deserialize(TJsonReaderFactory<>::Create(Text),Root)) return TEXT("ERROR: Invalid manifest JSON");
    const FString AssetRoot=TEXT("/Game/ThirdPerson/CityGenerated/SPB_Test");
    const FString SharedRoot=TEXT("/Game/ThirdPerson/CityGenerated/Shared/");
    FString TargetMap;
    const bool bSharedImport=Root->TryGetStringField(TEXT("target_map"),TargetMap);
    if(bSharedImport && World->GetOutermost()->GetName()!=TargetMap)
        return TEXT("ERROR: Manifest targets a different map");
    const FName GeneratedTag=bSharedImport ? FName(TEXT("CITYIMPORT_GENERATED_V1")) : FName(TEXT("SPB_GENERATED_TEST_V2"));
    UMaterialInterface* Material=bSharedImport
        ? LoadObject<UMaterialInterface>(nullptr,TEXT("/Game/ThirdPerson/CityGenerated/SPB_Test/M_CityWorldGrid.M_CityWorldGrid"))
        : PrepareCityWorldMaterial();
    if(!Material) return TEXT("ERROR: Could not save city world material");
    bool bUpdateExisting=false;
    Root->TryGetBoolField(TEXT("update_existing_only"),bUpdateExisting);
    if(bUpdateExisting && !bSharedImport)
    {
        TSet<UStaticMesh*> UpdatedMeshes;
        int32 Count=0;
        for(TActorIterator<ACityInstanceBatchActor> It(World);It;++It)
        {
            if(!It->ActorHasTag(TEXT("SPB_GENERATED_TEST_V2"))) continue;
            auto* C=It->Instances.Get();UStaticMesh* Mesh=C->GetStaticMesh();
            if(!Mesh) continue;
            FBox Bounds(ForceInit);TArray<FTransform> WorldTransforms;
            for(int32 I=0;I<C->GetInstanceCount();++I)
            {
                FTransform T;C->GetInstanceTransform(I,T,true);WorldTransforms.Add(T);
                Bounds+=Mesh->GetBoundingBox().TransformBy(T);
            }
            if(!Bounds.IsValid) continue;
            It->Modify();C->Modify();
            It->SetActorLocation(Bounds.GetCenter());It->SetPivotOffset(FVector::ZeroVector);
            for(int32 I=0;I<WorldTransforms.Num();++I) C->UpdateInstanceTransform(I,WorldTransforms[I],true,I==WorldTransforms.Num()-1,true);
            C->SetMaterial(0,Material);C->BuildTreeIfOutdated(false,true);
            if(!UpdatedMeshes.Contains(Mesh))
            {
                Mesh->SetMaterial(0,Material);Mesh->MarkPackageDirty();
                FSavePackageArgs Save;Save.TopLevelFlags=RF_Public|RF_Standalone;
                const FString File=FPackageName::LongPackageNameToFilename(Mesh->GetOutermost()->GetName(),FPackageName::GetAssetPackageExtension());
                if(!UPackage::SavePackage(Mesh->GetOutermost(),Mesh,*File,Save)) return TEXT("ERROR: Cannot save mesh material");
                UpdatedMeshes.Add(Mesh);
            }
            It->MarkPackageDirty();++Count;
        }
        World->MarkPackageDirty();return FString::Printf(TEXT("OK: Updated %d existing batches"),Count);
    }
    TMap<FString,UStaticMesh*> Meshes;
    // Complete asset preparation before changing level actors.
    const int32 TotalMeshes=Root->GetArrayField(TEXT("meshes")).Num();int32 DoneMeshes=0, ReusedMeshes=0;
    for(const auto& Value:Root->GetArrayField(TEXT("meshes")))
    {
        const auto& Obj=Value->AsObject();const FString Key=Obj->GetStringField(TEXT("key"));
        FString SafeKey=Key.Replace(TEXT("-"),TEXT("_"));
        FString PackageName=AssetRoot/TEXT("SM_")+SafeKey;
        if(bSharedImport)
        {
            if(!Obj->TryGetStringField(TEXT("asset_package"),PackageName) ||
               (!PackageName.StartsWith(SharedRoot) && !PackageName.StartsWith(AssetRoot/TEXT("SM_"))) ||
               !FPackageName::IsValidLongPackageName(PackageName))
                return TEXT("ERROR: Invalid city mesh package ")+PackageName;
            const FString ObjectPath=PackageName+TEXT(".")+FPackageName::GetLongPackageAssetName(PackageName);
            if(FPackageName::DoesPackageExist(PackageName))
            {
                UStaticMesh* Existing=LoadObject<UStaticMesh>(nullptr,*ObjectPath,nullptr,LOAD_NoWarn|LOAD_Quiet);
                if(!Existing) return TEXT("ERROR: City mesh package exists without its static mesh ")+PackageName;
                Meshes.Add(Key,Existing);
                ++ReusedMeshes;
                ++DoneMeshes;
                continue;
            }
            if(!PackageName.StartsWith(SharedRoot))
                return TEXT("ERROR: Referenced Petersburg mesh missing ")+PackageName;
        }
        const TArray<TSharedPtr<FJsonValue>>* Triangles=nullptr;
        if(!Obj->TryGetArrayField(TEXT("triangles_cm"),Triangles) || Triangles->IsEmpty())
            return TEXT("ERROR: Referenced city mesh is missing and the manifest contains no geometry ")+PackageName;
        UPackage* Package=CreatePackage(*PackageName);Package->FullyLoad();
        UStaticMesh* Mesh=FindObject<UStaticMesh>(Package,*FPackageName::GetLongPackageAssetName(PackageName));
        const bool bNew=Mesh==nullptr;
        if(bNew) Mesh=NewObject<UStaticMesh>(Package,*FPackageName::GetLongPackageAssetName(PackageName),RF_Public|RF_Standalone|RF_Transactional);
        Mesh->SetNumSourceModels(1);Mesh->GetStaticMaterials().Reset();Mesh->GetStaticMaterials().Add(FStaticMaterial(Material));
        FMeshDescription Description;FStaticMeshAttributes Attributes(Description);Attributes.Register();
        auto Positions=Attributes.GetVertexPositions();auto Normals=Attributes.GetVertexInstanceNormals();
        auto Tangents=Attributes.GetVertexInstanceTangents();auto Signs=Attributes.GetVertexInstanceBinormalSigns();
        auto UVs=Attributes.GetVertexInstanceUVs();UVs.SetNumChannels(1);
        FPolygonGroupID Group=Description.CreatePolygonGroup();
        Attributes.GetPolygonGroupMaterialSlotNames()[Group]=TEXT("CityShared");
        for(const auto& TriValue:*Triangles)
        {
            const auto& JTri=TriValue->AsArray();FVector3f P[3];
            for(int32 I=0;I<3;++I){const auto& V=JTri[I]->AsArray();P[I]=FVector3f(V[0]->AsNumber(),V[1]->AsNumber(),V[2]->AsNumber());}
            FVector3f Normal=FVector3f::CrossProduct(P[1]-P[0],P[2]-P[0]).GetSafeNormal();
            if(Normal.IsNearlyZero()) continue;
            // Rust/source geometry uses right-handed outward winding. Unreal's
            // stock meshes use the opposite winding while retaining outward normals.
            Swap(P[1],P[2]);
            FVector3f Tangent=(P[1]-P[0]).GetSafeNormal();
            TArray<FVertexInstanceID> Corners;
            for(int32 I=0;I<3;++I)
            {
                auto Vertex=Description.CreateVertex();Positions[Vertex]=P[I];auto VI=Description.CreateVertexInstance(Vertex);
                Normals[VI]=Normal;Tangents[VI]=Tangent;Signs[VI]=1;
                // Planar UVs with hard face normals. Initial benchmark uses a shared world grid.
                const FVector3f A=Normal.GetAbs();FVector2f UV;
                if(A.Z>=A.X&&A.Z>=A.Y) UV=FVector2f(P[I].X,P[I].Y)/100.f;
                else if(A.X>=A.Y) UV=FVector2f(P[I].Y,P[I].Z)/100.f;
                else UV=FVector2f(P[I].X,P[I].Z)/100.f;
                UVs.Set(VI,0,UV);Corners.Add(VI);
            }
            Description.CreatePolygon(Group,Corners);
        }
        auto& Settings=Mesh->GetSourceModel(0).BuildSettings;
        Settings.bRecomputeNormals=false;Settings.bRecomputeTangents=true;Settings.bGenerateLightmapUVs=false;
        Mesh->CreateMeshDescription(0,MoveTemp(Description));Mesh->CommitMeshDescription(0);Mesh->Build(false);
        Mesh->CreateBodySetup();
        if(Key==TEXT("box"))
        {
            auto* Body=Mesh->GetBodySetup();Body->AggGeom.EmptyElements();FKBoxElem Box;Box.X=100;Box.Y=100;Box.Z=100;Body->AggGeom.BoxElems.Add(Box);Body->InvalidatePhysicsData();Body->CreatePhysicsMeshes();
        }
        if(bNew) FAssetRegistryModule::AssetCreated(Mesh);
        Package->MarkPackageDirty();FSavePackageArgs Save;Save.TopLevelFlags=RF_Public|RF_Standalone;Save.SaveFlags=SAVE_NoError;
        const FString Filename=FPackageName::LongPackageNameToFilename(PackageName,FPackageName::GetAssetPackageExtension());
        if(!UPackage::SavePackage(Package,Mesh,*Filename,Save)) return TEXT("ERROR: Failed saving mesh ")+PackageName;
        Meshes.Add(Key,Mesh);
        ++DoneMeshes;
        UE_LOG(LogTemp,Display,TEXT("CITY_PROGRESS meshes %d/%d remaining=%d"),DoneMeshes,TotalMeshes,TotalMeshes-DoneMeshes);
    }
    TArray<AActor*> Old;
    for(TActorIterator<ACityInstanceBatchActor> It(World);It;++It) if(It->ActorHasTag(GeneratedTag)) Old.Add(*It);
    if(!bSharedImport) for(AActor* Actor:Old) World->EditorDestroyActor(Actor,true);
    int32 Batches=0,Instances=0;
    for(const auto& BatchValue:Root->GetArrayField(TEXT("batches")))
    {
        auto B=BatchValue->AsObject();const FString Key=B->GetStringField(TEXT("mesh"));
        auto Found=Meshes.Find(Key);if(!Found) return TEXT("ERROR: Missing mesh ")+Key;
        const auto& C=B->GetArrayField(TEXT("origin_cm"));FVector Origin(C[0]->AsNumber(),C[1]->AsNumber(),C[2]->AsNumber());
        ACityInstanceBatchActor* Actor=nullptr;
        if(bSharedImport)
        {
            FActorSpawnParameters Params;
            Params.OverrideLevel=World->GetCurrentLevel();
            Params.ObjectFlags|=RF_Transactional;
            Actor=World->SpawnActor<ACityInstanceBatchActor>(Origin,FRotator::ZeroRotator,Params);
        }
        else
        {
            Actor=Cast<ACityInstanceBatchActor>(GEditor->AddActor(World->GetCurrentLevel(),ACityInstanceBatchActor::StaticClass(),FTransform(Origin)));
        }
        if(!Actor) return TEXT("ERROR: Cannot spawn batch actor");
        Actor->Tags.Add(GeneratedTag);
        Actor->SetFolderPath(bSharedImport ? TEXT("CityImport/Buildings") : TEXT("SPB_Optimized/TestArea"));
        Actor->SourceCell=B->GetStringField(TEXT("cell"));
        Actor->SetActorLabel((bSharedImport ? FString(TEXT("City_")) : FString(TEXT("SPB_")))+Actor->SourceCell+TEXT("_")+Key);
        auto* Component=Actor->Instances.Get();Component->SetStaticMesh(*Found);Component->SetMaterial(0,Material);
        if(Key==TEXT("box")){Component->SetCollisionProfileName(TEXT("BlockAll"));Component->SetCollisionEnabled(ECollisionEnabled::QueryAndPhysics);}
        TArray<FTransform> Transforms;
        for(const auto& MatrixValue:B->GetArrayField(TEXT("transforms")))
        {
            const auto& Rows=MatrixValue->AsArray();double M[4][4];for(int32 I=0;I<4;++I){const auto& R=Rows[I]->AsArray();for(int32 J=0;J<4;++J) M[I][J]=R[J]->AsNumber();}
            FMatrix Matrix(FPlane(M[0][0],M[1][0],M[2][0],0),FPlane(M[0][1],M[1][1],M[2][1],0),FPlane(M[0][2],M[1][2],M[2][2],0),FPlane(M[0][3]-Origin.X,M[1][3]-Origin.Y,M[2][3]-Origin.Z,1));
            FTransform T(Matrix);if(T.ContainsNaN()) return TEXT("ERROR: Invalid transform");Transforms.Add(T);
        }
        // Rebase the batch around its actual aggregate bounds, not the grid corner.
        // Compensating every local transform preserves all world-space geometry.
        FBox Bounds(ForceInit);
        for(const FTransform& T:Transforms) Bounds+=(*Found)->GetBoundingBox().TransformBy(T);
        if(Bounds.IsValid)
        {
            const FVector Center=Bounds.GetCenter();
            Actor->SetActorLocation(Origin+Center);
            for(FTransform& T:Transforms) T.AddToTranslation(-Center);
        }
        if(bSharedImport)
        {
            const TArray<TSharedPtr<FJsonValue>>* SourceIds=nullptr;
            if(!B->TryGetArrayField(TEXT("source_ids"),SourceIds) || SourceIds->Num()!=Transforms.Num())
                return TEXT("ERROR: City batch source identity count mismatch");
            Actor->BuildingIds.Reserve(SourceIds->Num());
            for(const auto& SourceId:*SourceIds) Actor->BuildingIds.Add(FName(*SourceId->AsString()));
            Actor->bBuildingIdsInitialized=true;
        }
        if(bSharedImport) Component->bAutoRebuildTreeOnInstanceChanges=false;
        Component->AddInstances(Transforms,false,false,false);Component->BuildTreeIfOutdated(false,true);Actor->MarkPackageDirty();
        FVector GeographicPosition=Actor->GetActorLocation();GeographicPosition.Y=-GeographicPosition.Y;
        Actor->SetActorLocation(GeographicPosition);Actor->SetActorScale3D(FVector(1,-1,1));Actor->Tags.Add(bSharedImport ? FName(TEXT("CITY_GEO_EAST_SOUTH_UP")) : FName(TEXT("SPB_GEO_EAST_SOUTH_UP")));
        ++Batches;Instances+=Transforms.Num();
        if(Batches%100==0||Batches==Root->GetArrayField(TEXT("batches")).Num()) UE_LOG(LogTemp,Display,TEXT("CITY_PROGRESS groups %d/%d remaining=%d instances=%d"),Batches,Root->GetArrayField(TEXT("batches")).Num(),Root->GetArrayField(TEXT("batches")).Num()-Batches,Instances);
    }
    if(bSharedImport)
    {
        for(AActor* Actor:Old) World->EditorDestroyActor(Actor,true);
        UE_LOG(LogTemp,Display,TEXT("CITY_IMPORT_ASSETS created=%d reused=%d"),DoneMeshes-ReusedMeshes,ReusedMeshes);
    }
    World->MarkPackageDirty();
    if(bSharedImport)
        return FString::Printf(TEXT("OK: %d assets, %d spatial batches, %d instances; created=%d reused=%d"),Meshes.Num(),Batches,Instances,DoneMeshes-ReusedMeshes,ReusedMeshes);
    return FString::Printf(TEXT("OK: %d assets, %d spatial batches, %d instances"),Meshes.Num(),Batches,Instances);
#else
    return TEXT("ERROR: Editor only");
#endif
}
