from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.database_sample import DatabaseSample
  from ..models.table_size import TableSize





T = TypeVar("T", bound="DatabaseView")



@_attrs_define
class DatabaseView:
    """ The database now, and how it has grown (T2).

        Attributes:
            at (str): When measured, RFC 3339.
            size_bytes (int):
            tables (list[TableSize]):
            samples (list[DatabaseSample]): Hourly samples over the last 90 days, oldest first.
            growth_bytes_per_day (int | None | Unset): Bytes a day, over the samples of the last week; none without two.
     """

    at: str
    size_bytes: int
    tables: list[TableSize]
    samples: list[DatabaseSample]
    growth_bytes_per_day: int | None | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.database_sample import DatabaseSample # noqa: PLC0415
        from ..models.table_size import TableSize # noqa: PLC0415
        at = self.at

        size_bytes = self.size_bytes

        tables = []
        for tables_item_data in self.tables:
            tables_item = tables_item_data.to_dict()
            tables.append(tables_item)



        samples = []
        for samples_item_data in self.samples:
            samples_item = samples_item_data.to_dict()
            samples.append(samples_item)



        growth_bytes_per_day: int | None | Unset
        if isinstance(self.growth_bytes_per_day, Unset):
            growth_bytes_per_day = UNSET
        else:
            growth_bytes_per_day = self.growth_bytes_per_day


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "at": at,
            "size_bytes": size_bytes,
            "tables": tables,
            "samples": samples,
        })
        if growth_bytes_per_day is not UNSET:
            field_dict["growth_bytes_per_day"] = growth_bytes_per_day

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.database_sample import DatabaseSample # noqa: PLC0415
        from ..models.table_size import TableSize # noqa: PLC0415
        d = dict(src_dict)
        at = d.pop("at")

        size_bytes = d.pop("size_bytes")

        tables = []
        _tables = d.pop("tables")
        for tables_item_data in (_tables):
            tables_item = TableSize.from_dict(tables_item_data)



            tables.append(tables_item)


        samples = []
        _samples = d.pop("samples")
        for samples_item_data in (_samples):
            samples_item = DatabaseSample.from_dict(samples_item_data)



            samples.append(samples_item)


        def _parse_growth_bytes_per_day(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        growth_bytes_per_day = _parse_growth_bytes_per_day(d.pop("growth_bytes_per_day", UNSET))


        database_view = cls(
            at=at,
            size_bytes=size_bytes,
            tables=tables,
            samples=samples,
            growth_bytes_per_day=growth_bytes_per_day,
        )


        database_view.additional_properties = d
        return database_view

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
