from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.number_kind import NumberKind
from ...models.page_candidate import PageCandidate
from ...types import UNSET, Unset
from typing import cast



def _get_kwargs(
    *,
    account_id: str,
    country: str | Unset = UNSET,
    kind: NumberKind | Unset = UNSET,
    area_code: str | Unset = UNSET,
    contains: str | Unset = UNSET,
    locality: str | Unset = UNSET,
    limit: int | Unset = UNSET,

) -> dict[str, Any]:
    

    

    params: dict[str, Any] = {}

    params["account_id"] = account_id

    params["country"] = country

    json_kind: str | Unset = UNSET
    if not isinstance(kind, Unset):
        json_kind = kind.value

    params["kind"] = json_kind

    params["area_code"] = area_code

    params["contains"] = contains

    params["locality"] = locality

    params["limit"] = limit


    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}


    _kwargs: dict[str, Any] = {
        "method": "get",
        "url": "/api/v1/pstn/numbers/search",
        "params": params,
    }


    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | PageCandidate:
    if response.status_code == 200:
        response_200 = PageCandidate.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | PageCandidate]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: AuthenticatedClient | Client,
    account_id: str,
    country: str | Unset = UNSET,
    kind: NumberKind | Unset = UNSET,
    area_code: str | Unset = UNSET,
    contains: str | Unset = UNSET,
    locality: str | Unset = UNSET,
    limit: int | Unset = UNSET,

) -> Response[ErrorResponse | PageCandidate]:
    """ GET /pstn/numbers/search — numbers for sale on an account, each with
    what buying it needs and its price.

    Args:
        account_id (str):
        country (str | Unset):
        kind (NumberKind | Unset): A kind of number.
        area_code (str | Unset):
        contains (str | Unset):
        locality (str | Unset):
        limit (int | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | PageCandidate]
     """


    kwargs = _get_kwargs(
        account_id=account_id,
country=country,
kind=kind,
area_code=area_code,
contains=contains,
locality=locality,
limit=limit,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    *,
    client: AuthenticatedClient | Client,
    account_id: str,
    country: str | Unset = UNSET,
    kind: NumberKind | Unset = UNSET,
    area_code: str | Unset = UNSET,
    contains: str | Unset = UNSET,
    locality: str | Unset = UNSET,
    limit: int | Unset = UNSET,

) -> ErrorResponse | PageCandidate | None:
    """ GET /pstn/numbers/search — numbers for sale on an account, each with
    what buying it needs and its price.

    Args:
        account_id (str):
        country (str | Unset):
        kind (NumberKind | Unset): A kind of number.
        area_code (str | Unset):
        contains (str | Unset):
        locality (str | Unset):
        limit (int | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | PageCandidate
     """


    return sync_detailed(
        client=client,
account_id=account_id,
country=country,
kind=kind,
area_code=area_code,
contains=contains,
locality=locality,
limit=limit,

    ).parsed

async def asyncio_detailed(
    *,
    client: AuthenticatedClient | Client,
    account_id: str,
    country: str | Unset = UNSET,
    kind: NumberKind | Unset = UNSET,
    area_code: str | Unset = UNSET,
    contains: str | Unset = UNSET,
    locality: str | Unset = UNSET,
    limit: int | Unset = UNSET,

) -> Response[ErrorResponse | PageCandidate]:
    """ GET /pstn/numbers/search — numbers for sale on an account, each with
    what buying it needs and its price.

    Args:
        account_id (str):
        country (str | Unset):
        kind (NumberKind | Unset): A kind of number.
        area_code (str | Unset):
        contains (str | Unset):
        locality (str | Unset):
        limit (int | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | PageCandidate]
     """


    kwargs = _get_kwargs(
        account_id=account_id,
country=country,
kind=kind,
area_code=area_code,
contains=contains,
locality=locality,
limit=limit,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    *,
    client: AuthenticatedClient | Client,
    account_id: str,
    country: str | Unset = UNSET,
    kind: NumberKind | Unset = UNSET,
    area_code: str | Unset = UNSET,
    contains: str | Unset = UNSET,
    locality: str | Unset = UNSET,
    limit: int | Unset = UNSET,

) -> ErrorResponse | PageCandidate | None:
    """ GET /pstn/numbers/search — numbers for sale on an account, each with
    what buying it needs and its price.

    Args:
        account_id (str):
        country (str | Unset):
        kind (NumberKind | Unset): A kind of number.
        area_code (str | Unset):
        contains (str | Unset):
        locality (str | Unset):
        limit (int | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | PageCandidate
     """


    return (await asyncio_detailed(
        client=client,
account_id=account_id,
country=country,
kind=kind,
area_code=area_code,
contains=contains,
locality=locality,
limit=limit,

    )).parsed
