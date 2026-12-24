package e2e

import (
	"context"
	"fmt"
	"os"
	"testing"
	"time"

	"cloud.google.com/go/bigquery"
	storage "cloud.google.com/go/bigquery/storage/apiv1"
	pb "cloud.google.com/go/bigquery/storage/apiv1/storagepb"
	"google.golang.org/api/option"
	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/reflect/protodesc"
	"google.golang.org/protobuf/reflect/protoreflect"

	"google.golang.org/protobuf/types/descriptorpb"
	"google.golang.org/protobuf/types/dynamicpb"
)

func env(k, fallback string) string {
	if v := os.Getenv(k); v != "" {
		return v
	}
	return fallback
}

func TestBareEndpointEmptyArrayParameter(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	client, err := bigquery.NewClient(ctx, "e2e", option.WithoutAuthentication(), option.WithEndpoint(env("BIGQUERY_ENDPOINT", "http://127.0.0.1:9050")+"/"))
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()

	query := client.Query("SELECT ARRAY_LENGTH(@ids) AS n, 1 IN UNNEST(@ids) AS found")
	query.Parameters = []bigquery.QueryParameter{{Name: "ids", Value: []int64{}}}
	rows, err := query.Read(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var row []bigquery.Value
	if err := rows.Next(&row); err != nil {
		t.Fatal(err)
	}
	if len(row) != 2 || row[0] != int64(0) || row[1] != false {
		t.Fatalf("unexpected query row: %v", row)
	}
}

func TestSDK(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	project, dataset := "e2e", fmt.Sprintf("go_%d", time.Now().UnixNano())
	client, err := bigquery.NewClient(ctx, project, option.WithoutAuthentication(), option.WithEndpoint(env("BIGQUERY_ENDPOINT", "http://127.0.0.1:9050")+"/bigquery/v2/"))
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()
	ds := client.Dataset(dataset)
	if err = ds.Create(ctx, &bigquery.DatasetMetadata{}); err != nil {
		t.Fatal(err)
	}
	defer ds.DeleteWithContents(context.Background())
	table := ds.Table("items")
	if err = table.Create(ctx, &bigquery.TableMetadata{Schema: bigquery.Schema{&bigquery.FieldSchema{Name: "name", Type: bigquery.StringFieldType}, &bigquery.FieldSchema{Name: "count", Type: bigquery.IntegerFieldType}}}); err != nil {
		t.Fatal(err)
	}
	if _, err = table.Metadata(ctx); err != nil {
		t.Fatal(err)
	}
	if err = table.Inserter().Put(ctx, []struct {
		Name  string `bigquery:"name"`
		Count int64  `bigquery:"count"`
	}{{Name: "Ada", Count: 1}}); err != nil {
		t.Fatal(err)
	}
	q := client.Query(fmt.Sprintf("SELECT name, count FROM `%s.%s.items`", project, dataset))
	it, err := q.Read(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var row []bigquery.Value
	if err = it.Next(&row); err != nil {
		t.Fatal(err)
	}
	if len(row) != 2 || row[0] != "Ada" || row[1] != int64(1) {
		t.Fatalf("unexpected query row: %v", row)
	}
	conn, err := grpc.NewClient(env("BIGQUERY_STORAGE_ENDPOINT", "127.0.0.1:9060"), grpc.WithTransportCredentials(insecure.NewCredentials()))
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	writer, err := storage.NewBigQueryWriteClient(ctx, option.WithGRPCConn(conn))
	if err != nil {
		t.Fatal(err)
	}
	defer writer.Close()
	typString, typInt := descriptorpb.FieldDescriptorProto_TYPE_STRING, descriptorpb.FieldDescriptorProto_TYPE_INT64
	label := descriptorpb.FieldDescriptorProto_LABEL_OPTIONAL
	desc := &descriptorpb.DescriptorProto{Name: proto.String("Row"), Field: []*descriptorpb.FieldDescriptorProto{{Name: proto.String("name"), Number: proto.Int32(1), Label: &label, Type: &typString}, {Name: proto.String("count"), Number: proto.Int32(2), Label: &label, Type: &typInt}}}
	fd, err := protodesc.NewFile(&descriptorpb.FileDescriptorProto{Name: proto.String("row.proto"), Syntax: proto.String("proto2"), MessageType: []*descriptorpb.DescriptorProto{desc}}, nil)
	if err != nil {
		t.Fatal(err)
	}
	msg := dynamicpb.NewMessage(fd.Messages().Get(0))
	msg.Set(msg.Descriptor().Fields().ByName("name"), protoreflect.ValueOfString("Grace"))
	msg.Set(msg.Descriptor().Fields().ByName("count"), protoreflect.ValueOfInt64(2))
	data, err := proto.Marshal(msg)
	if err != nil {
		t.Fatal(err)
	}
	path := fmt.Sprintf("projects/%s/datasets/%s/tables/items", project, dataset)
	stream, err := writer.AppendRows(ctx)
	if err != nil {
		t.Fatal(err)
	}
	err = stream.Send(&pb.AppendRowsRequest{WriteStream: path + "/streams/_default", Rows: &pb.AppendRowsRequest_ProtoRows{ProtoRows: &pb.AppendRowsRequest_ProtoData{WriterSchema: &pb.ProtoSchema{ProtoDescriptor: desc}, Rows: &pb.ProtoRows{SerializedRows: [][]byte{data}}}}})
	if err != nil {
		t.Fatal(err)
	}
	res, err := stream.Recv()
	if err != nil {
		t.Fatal(err)
	}
	if res.GetError() != nil {
		t.Fatal(res.GetError())
	}
	stream.CloseSend()
	results, err := client.Query(fmt.Sprintf("SELECT name, count FROM `%s.%s.items` WHERE name = 'Grace'", project, dataset)).Read(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var written []bigquery.Value
	if err = results.Next(&written); err != nil {
		t.Fatal(err)
	}
	if len(written) != 2 || written[0] != "Grace" || written[1] != int64(2) {
		t.Fatalf("unexpected appended row: %v", written)
	}
	reader, err := storage.NewBigQueryReadClient(ctx, option.WithGRPCConn(conn))
	if err != nil {
		t.Fatal(err)
	}
	defer reader.Close()
	session, err := reader.CreateReadSession(ctx, &pb.CreateReadSessionRequest{Parent: "projects/" + project, ReadSession: &pb.ReadSession{Table: path, DataFormat: pb.DataFormat_ARROW}, MaxStreamCount: 1})
	if err != nil {
		t.Fatal(err)
	}
	rs, err := reader.ReadRows(ctx, &pb.ReadRowsRequest{ReadStream: session.Streams[0].Name})
	if err != nil {
		t.Fatal(err)
	}
	batch, err := rs.Recv()
	if err != nil {
		t.Fatal(err)
	}
	if batch.RowCount != 2 || len(batch.GetArrowRecordBatch().SerializedRecordBatch) == 0 {
		t.Fatalf("unexpected batch: %v", batch)
	}
	split, err := reader.SplitReadStream(ctx, &pb.SplitReadStreamRequest{Name: session.Streams[0].Name, Fraction: 0.5})
	if err != nil {
		t.Fatal(err)
	}
	if split.PrimaryStream == nil || split.RemainderStream == nil {
		t.Fatal("expected split streams")
	}
	for _, child := range []*pb.ReadStream{split.PrimaryStream, split.RemainderStream} {
		rows, err := reader.ReadRows(ctx, &pb.ReadRowsRequest{ReadStream: child.Name})
		if err != nil {
			t.Fatal(err)
		}
		result, err := rows.Recv()
		if err != nil || result.RowCount != 1 {
			t.Fatalf("unexpected split batch: %v, %v", result, err)
		}
	}
	parallel, err := reader.CreateReadSession(ctx, &pb.CreateReadSessionRequest{Parent: "projects/" + project, ReadSession: &pb.ReadSession{Table: path, DataFormat: pb.DataFormat_ARROW}, MaxStreamCount: 2})
	if err != nil {
		t.Fatal(err)
	}
	if len(parallel.Streams) != 2 {
		t.Fatalf("expected two streams, got %d", len(parallel.Streams))
	}
	if err = client.EnableStorageReadClient(ctx, option.WithGRPCConn(conn)); err != nil {
		t.Fatal(err)
	}
	accelerated := table.Read(ctx)
	if !accelerated.IsAccelerated() {
		t.Fatal("expected Storage Read acceleration")
	}
	var acceleratedRow []bigquery.Value
	if err = accelerated.Next(&acceleratedRow); err != nil {
		t.Fatal(err)
	}
	if len(acceleratedRow) != 2 {
		t.Fatalf("unexpected accelerated row: %v", acceleratedRow)
	}
}
