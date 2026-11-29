from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast

if TYPE_CHECKING:
  from ..models.table_size import TableSize





T = TypeVar("T", bound="PageSiteDatabaseViewDataItem")



@_attrs_define
class PageSiteDatabaseViewDataItem:
    """ A site's database, as its link last said (T5).

        Attributes:
            site_id (str):
            site_name (str):
            tenant_id (str):
            at (str): When the site measured it, RFC 3339.
            size_bytes (int):
            tables (list[TableSize]):
     """

    site_id: str
    site_name: str
    tenant_id: str
    at: str
    size_bytes: int
    tables: list[TableSize]
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.table_size import TableSize # noqa: PLC0415
        site_id = self.site_id

        site_name = self.site_name

        tenant_id = self.tenant_id

        at = self.at

        size_bytes = self.size_bytes

        tables = []
        for tables_item_data in self.tables:
            tables_item = tables_item_data.to_dict()
            tables.append(tables_item)




        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "site_id": site_id,
            "site_name": site_name,
            "tenant_id": tenant_id,
            "at": at,
            "size_bytes": size_bytes,
            "tables": tables,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.table_size import TableSize # noqa: PLC0415
        d = dict(src_dict)
        site_id = d.pop("site_id")

        site_name = d.pop("site_name")

        tenant_id = d.pop("tenant_id")

        at = d.pop("at")

        size_bytes = d.pop("size_bytes")

        tables = []
        _tables = d.pop("tables")
        for tables_item_data in (_tables):
            tables_item = TableSize.from_dict(tables_item_data)



            tables.append(tables_item)


        page_site_database_view_data_item = cls(
            site_id=site_id,
            site_name=site_name,
            tenant_id=tenant_id,
            at=at,
            size_bytes=size_bytes,
            tables=tables,
        )


        page_site_database_view_data_item.additional_properties = d
        return page_site_database_view_data_item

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
